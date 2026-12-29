//! The glass loupe shown above a text line when a canvas surface requests it
//! through `meridian_canvas_v1::text_loupe`: magnified 1.5x in a pill above
//! the reported line, clamped to the output, and faded out on hide, focus
//! loss, touch end, unmap, or destruction.

use std::time::Instant;

use wayland_server::protocol::wl_surface::WlSurface;

use crate::{
    animation::{Animated, Spring},
    geometry::{Logical, Point, Rectangle, Size},
    outputs::Output,
    render::CardIds,
    scene,
    shell::output_area,
    state::{Shell, State},
};

/// The pill, in the layout, and how much larger the text in it shows.
pub const SIZE: (f64, f64) = (120.0, 56.0);
pub const ZOOM: f64 = 1.5;
const ABOVE_LINE: f64 = 8.0;
const MIN_HEIGHT: f64 = 4.0;
const MAX_HEIGHT: f64 = 200.0;

#[derive(Debug)]
pub struct TextLoupe {
    owner: Option<WlSurface>,
    at: Point<f64, Logical>,
    shown: Animated,
    line: Rectangle<f64, Logical>,
    pub card: CardIds,
}

impl Default for TextLoupe {
    fn default() -> Self {
        Self {
            owner: None,
            at: Point::default(),
            shown: Animated::at(0.0),
            line: Rectangle::default(),
            card: CardIds::new(),
        }
    }
}

/// What the loupe shows on an output and how: where the pill is, what of
/// the layout it shows larger, and how far it shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    pub pill: Rectangle<f64, Logical>,
    pub source: Rectangle<f64, Logical>,
    pub alpha: f32,
}

impl TextLoupe {
    pub fn animating(&self, now: Instant) -> bool {
        !self.shown.done(now)
    }

    pub(crate) fn reset_immediate(&mut self) {
        self.owner = None;
        self.shown = Animated::at(0.0);
    }
}

fn clamp_height(height: f64) -> Option<f64> {
    (height.is_finite() && height > 0.0).then(|| height.clamp(MIN_HEIGHT, MAX_HEIGHT))
}

fn clamp_to_surface(x: f64, y: f64, height: f64, size: Size<i32, Logical>) -> Option<(f64, f64)> {
    if size.w <= 0 || size.h <= 0 {
        return None;
    }
    let width = f64::from(size.w);
    let surface_h = f64::from(size.h);
    Some((
        x.clamp(0.0, width),
        y.clamp(0.0, (surface_h - height).max(0.0)),
    ))
}

fn placed(
    line: Rectangle<f64, Logical>,
    across: f64,
    area: Rectangle<f64, Logical>,
) -> (Rectangle<f64, Logical>, Rectangle<f64, Logical>) {
    let (width, height) = SIZE;
    let source_size = Size::from((width / ZOOM, height / ZOOM));
    let middle_y = line.loc.y + line.size.h / 2.0;
    let source = Rectangle::new(
        Point::from((across - source_size.w / 2.0, middle_y - source_size.h / 2.0)),
        source_size,
    );
    let most_x = (area.loc.x + area.size.w - width).max(area.loc.x);
    let x = (across - width / 2.0).clamp(area.loc.x, most_x);
    let most_y = (area.loc.y + area.size.h - height).max(area.loc.y);
    let y = (line.loc.y - ABOVE_LINE - height).clamp(area.loc.y, most_y);
    (
        Rectangle::new(Point::from((x, y)), Size::from(SIZE)),
        source,
    )
}

impl Shell {
    /// What the loupe shows on `output` at `now`, when it shows there.
    pub fn text_loupe_view(&self, output: &Output, now: Instant) -> Option<View> {
        let loupe = &self.text_loupe;
        let alpha = loupe.shown.value(now).clamp(0.0, 1.0) as f32;
        if alpha <= 0.0 {
            return None;
        }
        let area = output_area(output).to_f64();
        if !area.contains(loupe.at) {
            return None;
        }
        let (pill, source) = placed(loupe.line, loupe.at.x, area);
        Some(View {
            pill,
            source,
            alpha,
        })
    }
}

fn loupe_root_surface(surface: &WlSurface) -> WlSurface {
    /// Caps subsurface/popup ancestor walks against malformed parent chains.
    const MAX_DEPTH: usize = 64;

    let mut current = surface.clone();
    for _ in 0..MAX_DEPTH {
        if let Some(parent) = crate::compositor::get_parent(&current) {
            current = parent;
            continue;
        }
        if let Some(parent) = crate::xdg::popup_of(&current).and_then(|popup| popup.parent()) {
            current = parent;
            continue;
        }
        break;
    }
    current
}

impl State {
    fn may_show_text_loupe(&self, surface: &WlSurface) -> bool {
        if self.locked() {
            return false;
        }
        let root = loupe_root_surface(surface);
        if self.shell.window_by_surface(&root).is_some() {
            let focus = self.seat.keyboard.current_focus();
            return focus == Some(surface)
                || focus == Some(&root)
                || self.seat.touch.has_finger_on(surface)
                || self.seat.touch.has_finger_on(&root);
        }
        self.layer_of(&root).is_some()
    }

    pub(crate) fn set_text_loupe(&mut self, surface: &WlSurface, x: f64, y: f64, height: f64) {
        if !self.may_show_text_loupe(surface) {
            self.clear_text_loupe_for(surface);
            return;
        }
        let Some(height) = (x.is_finite() && y.is_finite())
            .then(|| clamp_height(height))
            .flatten()
        else {
            self.clear_text_loupe_for(surface);
            return;
        };
        let Some((origin, view)) = self.shell.surface_origin(surface).zip(scene::view(surface))
        else {
            self.clear_text_loupe_for(surface);
            return;
        };
        let Some((x, y)) = clamp_to_surface(x, y, height, view.dst) else {
            self.clear_text_loupe_for(surface);
            return;
        };
        let origin = origin.to_f64();
        let loupe = &mut self.shell.text_loupe;
        loupe.owner = Some(surface.clone());
        loupe.at = Point::from((origin.x + x, origin.y + y + height / 2.0));
        loupe.line = Rectangle::new((origin.x + x, origin.y + y).into(), (0.0, height).into());
        loupe.shown = Animated::at(1.0);
        self.queue_frame();
    }

    pub(crate) fn clear_text_loupe_for(&mut self, surface: &WlSurface) {
        if self
            .shell
            .text_loupe
            .owner
            .as_ref()
            .is_none_or(|owner| owner == surface)
        {
            self.hide_text_loupe();
        }
    }

    pub(crate) fn hide_text_loupe(&mut self) {
        let spring = self.shell.desktop.animations.spring_calm(Spring::SWIFT);
        let loupe = &mut self.shell.text_loupe;
        loupe.owner = None;
        if loupe.shown.target() > 0.0 {
            loupe.shown = loupe.shown.toward(0.0, spring, Instant::now());
            self.queue_frame();
        }
    }
}

#[cfg(test)]
mod tests;
