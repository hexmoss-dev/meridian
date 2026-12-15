//! wlr-screencopy: an output, or a part of it, copied once into a client's
//! buffer, as the screenshot portal and older screenshot tools ask for it.

use std::sync::atomic::{AtomicBool, Ordering};

use wayland_protocols_wlr::screencopy::v1::server::{
    zwlr_screencopy_frame_v1::{self, Flags, ZwlrScreencopyFrameV1},
    zwlr_screencopy_manager_v1::{self, ZwlrScreencopyManagerV1},
};
use wayland_server::{Client, DataInit, DisplayHandle, New, Resource};

use super::{SHM_FORMATS, write_into};
use crate::{
    backend::{Capture, CaptureInto},
    control::Image,
    dispatch::{Binds, Requests},
    geometry::{Logical, Physical, Rectangle, Size},
    outputs::Output,
    security::unsandboxed,
    shell::output_area,
    state::State,
};

const VERSION: u32 = 3;

pub fn create_global(display: &DisplayHandle) {
    display.create_global::<State, ZwlrScreencopyManagerV1, _>(VERSION, ManagerGlobal);
}

#[derive(Debug)]
struct ManagerGlobal;

impl Binds<ZwlrScreencopyManagerV1> for ManagerGlobal {
    fn bind(
        &self,
        _state: &mut State,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<ZwlrScreencopyManagerV1>,
        data_init: &mut DataInit<'_, State>,
    ) {
        data_init.init(resource, Manager);
    }

    fn can_view(&self, client: &Client) -> bool {
        unsandboxed(client)
    }
}

#[derive(Debug)]
struct Manager;

impl Requests<ZwlrScreencopyManagerV1> for Manager {
    fn request(
        &self,
        state: &mut State,
        _client: &Client,
        _resource: &ZwlrScreencopyManagerV1,
        request: zwlr_screencopy_manager_v1::Request,
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        let (frame, overlay_cursor, output, part) = match request {
            zwlr_screencopy_manager_v1::Request::CaptureOutput {
                frame,
                overlay_cursor,
                output,
            } => (frame, overlay_cursor, output, None),
            zwlr_screencopy_manager_v1::Request::CaptureOutputRegion {
                frame,
                overlay_cursor,
                output,
                x,
                y,
                width,
                height,
                ..
            } => (
                frame,
                overlay_cursor,
                output,
                Some(Rectangle::<i32, Logical>::new(
                    (x, y).into(),
                    (width, height).into(),
                )),
            ),
            _ => return,
        };
        let output = Output::from_resource(&output).filter(|output| state.lit(output));
        let region = output.as_ref().and_then(|output| region(output, part));
        let frame = data_init.init(
            frame,
            FrameData {
                output: output.clone(),
                region: region.unwrap_or_default(),
                cursor: overlay_cursor != 0,
                used: AtomicBool::new(false),
            },
        );
        let Some(region) = region else {
            frame.failed();
            return;
        };
        let (width, height) = (region.size.w.unsigned_abs(), region.size.h.unsigned_abs());
        for (format, _) in SHM_FORMATS {
            frame.buffer(format, width, height, width * 4);
        }
        if frame.version() >= 3 {
            frame.buffer_done();
        }
    }
}

fn region(
    output: &Output,
    part: Option<Rectangle<i32, Logical>>,
) -> Option<Rectangle<i32, Physical>> {
    let mode = output.current_mode()?;
    let whole = Rectangle::from_size(mode.size);
    let Some(part) = part else {
        return Some(whole);
    };
    if part.size.w <= 0 || part.size.h <= 0 {
        return None;
    }
    let transform = output.current_transform();
    let scale = output.current_scale();
    let area = output_area(output);
    let part = Rectangle::new(part.loc, part.size)
        .intersection(Rectangle::from_size(area.size))
        .filter(|rect| !rect.is_empty())?;
    let shown = transform.transform_size(mode.size);
    let physical = Rectangle::from_size(shown)
        .intersection(part.to_physical_precise_round(scale))
        .filter(|rect| !rect.is_empty())?;
    whole
        .intersection(transform.invert().transform_rect_in(physical, &shown))
        .filter(|rect| !rect.is_empty())
}

#[derive(Debug)]
struct FrameData {
    output: Option<Output>,
    region: Rectangle<i32, Physical>,
    cursor: bool,
    used: AtomicBool,
}

impl Requests<ZwlrScreencopyFrameV1> for FrameData {
    fn request(
        &self,
        state: &mut State,
        _client: &Client,
        resource: &ZwlrScreencopyFrameV1,
        request: zwlr_screencopy_frame_v1::Request,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        let (buffer, with_damage) = match request {
            zwlr_screencopy_frame_v1::Request::Copy { buffer } => (buffer, false),
            zwlr_screencopy_frame_v1::Request::CopyWithDamage { buffer } => (buffer, true),
            _ => return,
        };
        if self.used.swap(true, Ordering::Relaxed) {
            resource.post_error(
                zwlr_screencopy_frame_v1::Error::AlreadyUsed,
                "the frame was already copied",
            );
            return;
        }
        let size = self.region.size;
        let offered = crate::shm::buffer_of(&buffer).is_some_and(|shm| {
            shm.size() == Size::from((size.w, size.h))
                && SHM_FORMATS
                    .iter()
                    .any(|&(_, fourcc)| fourcc as u32 == shm.fourcc())
        });
        if !offered {
            resource.post_error(
                zwlr_screencopy_frame_v1::Error::InvalidBuffer,
                "the buffer is not in memory in a size and format given",
            );
            return;
        }
        let Some(output) = self.output.clone().filter(|output| state.lit(output)) else {
            resource.failed();
            return;
        };
        let frame = resource.clone();
        let done = Box::new(move |image: Result<Image, &str>| {
            if !image.is_ok_and(|image| write_into(&buffer, &image)) {
                frame.failed();
                return;
            }
            frame.flags(Flags::empty());
            if with_damage {
                frame.damage(0, 0, size.w.unsigned_abs(), size.h.unsigned_abs());
            }
            let ready = crate::clock::now();
            let seconds = ready.as_secs();
            frame.ready((seconds >> 32) as u32, seconds as u32, ready.subsec_nanos());
        });
        state.capture_output(
            &output,
            Capture {
                cursor: self.cursor,
                as_shown: false,
                into: CaptureInto::Memory {
                    region: self.region,
                    done,
                },
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::region;
    use crate::{
        geometry::{Logical, Physical, Rectangle, Transform},
        outputs::{Mode, Output, PhysicalProperties, Subpixel},
    };

    fn test_output(size: (i32, i32), scale: f64, transform: Transform) -> Output {
        let output = Output::new(
            "TEST-1".to_owned(),
            PhysicalProperties {
                size: (0, 0).into(),
                subpixel: Subpixel::Unknown,
                make: String::new(),
                model: String::new(),
                serial_number: String::new(),
            },
        );
        let mode = Mode {
            size: size.into(),
            refresh: 60_000,
        };
        output.change_current_state(
            Some(mode),
            Some(transform),
            Some(scale),
            Some((0, 0).into()),
        );
        output
    }

    #[test]
    fn screencopy_region_inverse_transforms_rotated_logical_subregions() {
        let panel = (1800, 2880);
        let output = test_output(panel, 2.0, Transform::_270);
        let part = Rectangle::<i32, Logical>::new((1000, 100).into(), (400, 200).into());
        assert_eq!(
            region(&output, Some(part)),
            Some(Rectangle::<i32, Physical>::new(
                (1200, 2000).into(),
                (400, 800).into(),
            ))
        );

        for transform in Transform::ALL {
            let rotated = test_output(panel, 2.0, transform);
            let shown = transform.transform_size(panel.into());
            let logical = Rectangle::<i32, Logical>::new((100, 50).into(), (200, 150).into());
            let physical = logical.to_physical_precise_round(2.0);
            let expected = transform.invert().transform_rect_in(physical, &shown);
            assert_eq!(
                region(&rotated, Some(logical)),
                Some(expected),
                "{transform:?}"
            );
        }

        assert_eq!(
            region(
                &output,
                Some(Rectangle::<i32, Logical>::new(
                    (10, 10).into(),
                    (0, 50).into()
                ))
            ),
            None
        );
    }
}
