//! Windows shown from their own buffers on overlay planes above the frame
//! drawn, guarded against the flicker of a window going on and off one: a
//! window goes on only once it stayed fit for a while, longer each time it
//! came off, a layout the card has not shown yet is tried with
//! `TEST_ONLY` first, and a window comes off in the commit that draws it again.

use std::rc::Rc;

use meridian_kms::{Format, Framebuffer, KmsError, Plane, Request, drm::control::crtc};

use super::screen::{commit::reset_plane_rotation, raw};
use crate::{
    geometry::{Physical, Rectangle},
    scene::{ClientBuffer, Id},
};

/// The frames a window stays fit for before it goes on a plane, at first.
const STABLE_FRAMES: u32 = 10;
/// The most frames it waits, after coming off again and again.
const MAX_FRAMES: u32 = 240;
/// How many frames a window that stopped being fit is remembered.
const REMEMBERED_FRAMES: u32 = 600;

#[derive(Clone)]
pub(super) struct OnPlane {
    pub id: Id,
    pub framebuffer: Rc<Framebuffer>,
    pub held: ClientBuffer,
    pub format: Format,
    pub src: [u64; 4],
    pub dst: Rectangle<i32, Physical>,
}

impl OnPlane {
    fn laid_out_as(&self, other: &Self) -> bool {
        plane_layout_matches(
            (self.format, self.src, self.dst, self.held.encoding),
            (other.format, other.src, other.dst, other.held.encoding),
        )
    }

    fn same_as(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.framebuffer, &other.framebuffer) && self.laid_out_as(other)
    }
}

fn plane_layout_matches(
    first: (
        Format,
        [u64; 4],
        Rectangle<i32, Physical>,
        meridian_vulkan::Encoding,
    ),
    second: (
        Format,
        [u64; 4],
        Rectangle<i32, Physical>,
        meridian_vulkan::Encoding,
    ),
) -> bool {
    first == second
}

pub(super) struct Overlay {
    pub plane: Plane,
    pub zpos: Option<u64>,
    pub wanted: Option<OnPlane>,
    committed: Committed,
    queued: bool,
    shown: Option<OnPlane>,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Zpos {
    pub value: u64,
    pub mutable: bool,
    pub range: Option<(u64, u64)>,
}

impl Zpos {
    pub fn of(plane: &Plane) -> Option<Self> {
        let prop = plane.props.get("zpos")?;
        Some(Self {
            value: prop.value,
            mutable: prop.mutable,
            range: prop.range(),
        })
    }

    pub fn base(self) -> u64 {
        if self.mutable {
            self.range.map_or(self.value, |(low, _)| low)
        } else {
            self.value
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AssignedZpos {
    /// Immutable plane already ordered above primary and below cursor.
    Inherited,
    /// Mutable plane explicitly assigned this `zpos` in atomic commits.
    Set(u64),
}

impl AssignedZpos {
    pub fn explicit(self) -> Option<u64> {
        match self {
            Self::Inherited => None,
            Self::Set(value) => Some(value),
        }
    }
}

/// Picks how `overlay` orders between `primary` and any `cursor`, or `None`
/// when it cannot sit above `primary` and below `cursor`.
pub(super) fn choose_zpos(
    overlay: Zpos,
    primary: Zpos,
    cursor: Option<Zpos>,
    index: u64,
) -> Option<AssignedZpos> {
    let base = primary.base();
    let (zpos, assigned) = if overlay.mutable {
        let (low, high) = overlay.range?;
        let target = base.checked_add(1)?.checked_add(index)?.max(low);
        if target > high {
            return None;
        }
        (target, AssignedZpos::Set(target))
    } else {
        if overlay.value <= base {
            return None;
        }
        (overlay.value, AssignedZpos::Inherited)
    };
    let below_cursor = cursor.is_none_or(|cursor_zpos| {
        if cursor_zpos.mutable {
            cursor_zpos.range.is_some_and(|(_, c_high)| zpos < c_high)
        } else {
            zpos < cursor_zpos.value
        }
    });
    below_cursor.then_some(assigned)
}

enum Committed {
    Unknown,
    Off,
    On(OnPlane),
}

impl Overlay {
    pub fn new(plane: Plane, zpos: AssignedZpos) -> Self {
        Self {
            plane,
            zpos: zpos.explicit(),
            wanted: None,
            committed: Committed::Unknown,
            queued: false,
            shown: None,
        }
    }

    pub fn effective_zpos(&self) -> Option<u64> {
        self.zpos.or_else(|| self.plane.props.value("zpos"))
    }

    /// The window it shows as last committed.
    pub fn committed_id(&self) -> Option<Id> {
        match &self.committed {
            Committed::On(on) => Some(on.id),
            Committed::Unknown | Committed::Off => None,
        }
    }

    /// Whether it shows nothing, as wanted and as committed.
    pub fn is_off(&self) -> bool {
        self.wanted.is_none() && matches!(self.committed, Committed::Off)
    }

    /// Whether what is wanted differs from what was committed.
    pub fn changed(&self) -> bool {
        match (&self.wanted, &self.committed) {
            (Some(wanted), Committed::On(committed)) => !wanted.same_as(committed),
            (None, Committed::Off) => false,
            _ => true,
        }
    }

    /// Whether what is wanted is a layout the card has not taken yet.
    pub fn untried(&self) -> bool {
        match (&self.wanted, &self.committed) {
            (Some(wanted), Committed::On(committed)) => !wanted.laid_out_as(committed),
            (Some(_), _) => true,
            (None, _) => false,
        }
    }

    /// Sets in `request` what it is wanted to show on `crtc`, if it differs
    /// from what was committed or `all`.
    pub fn build(
        &self,
        request: &mut Request,
        crtc: crtc::Handle,
        all: bool,
    ) -> Result<(), KmsError> {
        if !all && !self.changed() {
            return Ok(());
        }
        let (plane, props) = (self.plane.handle, &self.plane.props);
        let Some(on) = &self.wanted else {
            request.set(plane, props, "FB_ID", 0)?;
            return request.set(plane, props, "CRTC_ID", 0);
        };
        request.set(plane, props, "FB_ID", raw(on.framebuffer.handle()))?;
        request.set(plane, props, "CRTC_ID", raw(crtc))?;
        if all {
            reset_plane_rotation(request, &self.plane)?;
        }
        if let Some(zpos) = self.zpos {
            request.set(plane, props, "zpos", zpos)?;
        }
        super::yuv::set_encoding(request, &self.plane, &on.held)?;
        let [x, y, width, height] = on.src;
        request.set(plane, props, "SRC_X", x)?;
        request.set(plane, props, "SRC_Y", y)?;
        request.set(plane, props, "SRC_W", width)?;
        request.set(plane, props, "SRC_H", height)?;
        let dst = on.dst;
        request.set(plane, props, "CRTC_X", i64::from(dst.loc.x).cast_unsigned())?;
        request.set(plane, props, "CRTC_Y", i64::from(dst.loc.y).cast_unsigned())?;
        request.set(
            plane,
            props,
            "CRTC_W",
            u64::from(dst.size.w.cast_unsigned()),
        )?;
        request.set(
            plane,
            props,
            "CRTC_H",
            u64::from(dst.size.h.cast_unsigned()),
        )
    }

    /// What is wanted was committed.
    pub fn queued_now(&mut self) {
        self.committed = self.wanted.clone().map_or(Committed::Off, Committed::On);
        self.queued = true;
    }

    /// The display showed what was queued; the buffer it showed before is
    /// the client's again.
    pub fn shown(&mut self) {
        if std::mem::take(&mut self.queued) {
            self.shown = match &self.committed {
                Committed::On(on) => Some(on.clone()),
                Committed::Unknown | Committed::Off => None,
            };
        }
    }

    pub fn forget_queued(&mut self) {
        self.committed = Committed::Unknown;
        self.queued = false;
    }

    /// Another session had the display.
    pub fn taken_back(&mut self) {
        self.committed = Committed::Unknown;
        self.queued = false;
        self.shown = None;
    }

    /// Lets go of the buffer shown without taking it off the display.
    pub fn leave_shown(&self) {
        if let Some(shown) = &self.shown {
            shown.framebuffer.leave();
        }
    }
}

#[derive(Default)]
pub(super) struct Promotions {
    streaks: Vec<Streak>,
}

struct Streak {
    id: Id,
    geometry: Rectangle<i32, Physical>,
    frames: u32,
    needed: u32,
    /// The frames since it was last fit.
    unfit: u32,
}

impl Promotions {
    /// Takes in a frame's `fit` windows, with where each is, and the windows
    /// on a plane as it came; the fit ones that may be on a plane. One on a
    /// plane may move there; one that is not yet waits until it stays put.
    pub fn frame(&mut self, fit: &[(Id, Rectangle<i32, Physical>)], on: &[Id]) -> Vec<Id> {
        for streak in &mut self.streaks {
            if !fit.iter().any(|(id, _)| *id == streak.id) {
                if streak.frames > 0 && on.contains(&streak.id) {
                    streak.needed = (streak.needed * 2).min(MAX_FRAMES);
                }
                streak.frames = 0;
                streak.unfit += 1;
            }
        }
        self.streaks
            .retain(|streak| streak.unfit < REMEMBERED_FRAMES);
        let mut promoted = Vec::new();
        for &(id, geometry) in fit {
            let index = self
                .streaks
                .iter()
                .position(|streak| streak.id == id)
                .unwrap_or_else(|| {
                    self.streaks.push(Streak {
                        id,
                        geometry,
                        frames: 0,
                        needed: STABLE_FRAMES,
                        unfit: 0,
                    });
                    self.streaks.len() - 1
                });
            let streak = &mut self.streaks[index];
            streak.unfit = 0;
            streak.frames = if streak.geometry == geometry || on.contains(&id) {
                streak.frames + 1
            } else {
                1
            };
            streak.geometry = geometry;
            if streak.frames >= streak.needed {
                promoted.push(id);
            }
        }
        promoted
    }

    /// The card did not take `id` on a plane: it waits the longest before
    /// it is tried again.
    pub fn refused(&mut self, id: Id) {
        if let Some(streak) = self.streaks.iter_mut().find(|streak| streak.id == id) {
            streak.frames = 0;
            streak.needed = MAX_FRAMES;
        }
    }
}

#[cfg(test)]
mod tests;
