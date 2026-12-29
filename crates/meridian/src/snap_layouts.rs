//! Snap layouts: the pointer resting on a window's maximize button brings up,
//! under it, the ways the window can lie on its output: halves, thirds and
//! quarters. The part clicked lays the window there.

use std::time::{Duration, Instant};

use crate::{
    animation::{Animated, MotionStyle, Spring},
    geometry::{Logical, Point, Rectangle},
    outputs::Output,
    render::CardIds,
    scene::Id,
    settings::{TileGaps, WindowButton},
    shell::output_area,
    state::State,
    tiling::Tile,
    titlebar::Titlebar,
    window::WindowId,
};

/// How long the pointer rests on the button before the layouts show.
const SHOW_AFTER: Duration = Duration::from_millis(400);
const LAYOUTS: [&[Tile]; 5] = [
    &[Tile::LEFT, Tile::RIGHT],
    &[Tile::LEFT_TWO_THIRDS, Tile::RIGHT_THIRD],
    &[Tile::LEFT_THIRD, Tile::RIGHT_TWO_THIRDS],
    &[Tile::LEFT_THIRD, Tile::MIDDLE_THIRD, Tile::RIGHT_THIRD],
    &[
        Tile::TOP_LEFT,
        Tile::TOP_RIGHT,
        Tile::BOTTOM_LEFT,
        Tile::BOTTOM_RIGHT,
    ],
];
const LAYOUT_WIDTH: i32 = 72;
const LAYOUT_HEIGHT: i32 = 45;
const PADDING: f64 = 10.0;
const SPACING: f64 = 10.0;
const PART_GAP: f64 = 2.0;
const DROP: f64 = 4.0;
pub const PANEL_RADIUS: f64 = 16.0;
pub const PART_RADIUS: f64 = 4.0;
/// Premultiplied, on the switcher's panel color.
pub const PART_COLOR: [f32; 4] = [0.55, 0.55, 0.57, 1.0];

/// The pointer on a maximize button, and the layouts once it stayed there.
#[derive(Debug)]
pub struct SnapLayouts {
    pub window: WindowId,
    pub output: Output,
    button: Rectangle<f64, Logical>,
    since: Instant,
    fade: Animated,
    pub style: MotionStyle,
    pub reduced: bool,
    /// In the layout.
    pub panel: Rectangle<f64, Logical>,
    pub layout_count: usize,
    pub parts: Vec<Part>,
    pub hovered: Option<usize>,
    pub card: CardIds,
}

/// A part of a layout's picture, which lays the window over that tile.
#[derive(Debug)]
pub struct Part {
    pub tile: Tile,
    /// Index of the layout group (`0..layout_count`) this tile belongs to.
    pub group: usize,
    /// In the layout.
    pub area: Rectangle<f64, Logical>,
    pub id: Id,
    pub hover_lift: Animated,
}

impl SnapLayouts {
    #[cfg(test)]
    fn new(
        window: WindowId,
        output: Output,
        button: Rectangle<f64, Logical>,
        since: Instant,
        spring: Spring,
    ) -> Self {
        Self::new_filtered(
            window,
            output,
            button,
            since,
            (spring, MotionStyle::DepthPeel, false),
            |_| true,
        )
        .expect("default snap layouts are non-empty")
    }

    fn new_filtered(
        window: WindowId,
        output: Output,
        button: Rectangle<f64, Logical>,
        since: Instant,
        (spring, style, reduced): (Spring, MotionStyle, bool),
        allow: impl Fn(Tile) -> bool,
    ) -> Option<Self> {
        let layouts: Vec<&[Tile]> = LAYOUTS
            .iter()
            .copied()
            .filter(|layout| layout.iter().any(|&tile| allow(tile)))
            .collect();
        if layouts.is_empty() {
            return None;
        }
        let panel = panel_under_count(button, output_area(&output).to_f64(), layouts.len());
        Some(Self {
            window,
            output,
            button,
            since,
            fade: Animated::at(0.0).toward(1.0, spring, since + SHOW_AFTER),
            style,
            reduced,
            panel,
            layout_count: layouts.len(),
            parts: parts_for(panel, &layouts, allow),
            hovered: None,
            card: CardIds::new(),
        })
    }

    pub fn shown(&self, now: Instant) -> bool {
        now.duration_since(self.since) >= SHOW_AFTER
    }

    /// Unclamped reveal progress for spring choreography (0 before delay, 1 at rest).
    pub fn progress(&self, now: Instant) -> f64 {
        if self.shown(now) {
            self.fade.value(now)
        } else {
            0.0
        }
    }

    /// Whether this panel is currently fading out.
    pub fn closing(&self) -> bool {
        self.fade.target() <= 0.0
    }

    /// How much of them shows, from 0 to 1.
    pub fn alpha(&self, now: Instant) -> f32 {
        self.progress(now).clamp(0.0, 1.0) as f32
    }

    pub fn animating(&self, now: Instant) -> bool {
        self.shown(now)
            && (!self.fade.done(now) || self.parts.iter().any(|part| !part.hover_lift.done(now)))
    }

    /// When this panel will start fading in, while still in its initial delay.
    pub fn shows_at(&self, now: Instant) -> Option<Instant> {
        (!self.shown(now)).then_some(self.since + SHOW_AFTER)
    }

    fn holds(&self, point: Point<f64, Logical>, now: Instant) -> bool {
        if self.button.contains(point) {
            return true;
        }
        let top = self.button.loc.y + self.button.size.h;
        let between = Rectangle::new(
            (self.panel.loc.x, top).into(),
            (self.panel.size.w, self.panel.loc.y - top).into(),
        );
        self.shown(now) && (self.panel.contains(point) || between.contains(point))
    }

    fn part_at(&self, point: Point<f64, Logical>) -> Option<usize> {
        self.parts.iter().position(|part| part.area.contains(point))
    }
}

#[cfg(test)]
fn panel_under(
    button: Rectangle<f64, Logical>,
    output: Rectangle<f64, Logical>,
) -> Rectangle<f64, Logical> {
    panel_under_count(button, output, LAYOUTS.len())
}

fn panel_under_count(
    button: Rectangle<f64, Logical>,
    output: Rectangle<f64, Logical>,
    layout_count: usize,
) -> Rectangle<f64, Logical> {
    let count = layout_count.max(1) as f64;
    let width = 2.0 * PADDING + count * f64::from(LAYOUT_WIDTH) + (count - 1.0) * SPACING;
    let height = 2.0 * PADDING + f64::from(LAYOUT_HEIGHT);
    let x = (button.loc.x + button.size.w / 2.0 - width / 2.0)
        .min(output.loc.x + output.size.w - width)
        .max(output.loc.x);
    let y = (button.loc.y + button.size.h + DROP)
        .min(output.loc.y + output.size.h - height)
        .max(output.loc.y);
    Rectangle::new((x, y).into(), (width, height).into())
}

#[cfg(test)]
fn parts(panel: Rectangle<f64, Logical>) -> Vec<Part> {
    parts_for(panel, &LAYOUTS, |_| true)
}

fn parts_for(
    panel: Rectangle<f64, Logical>,
    layouts: &[&[Tile]],
    allow: impl Fn(Tile) -> bool,
) -> Vec<Part> {
    let mut parts = Vec::new();
    let mut x = panel.loc.x + PADDING;
    for (group, &layout) in layouts.iter().enumerate() {
        let picture = Rectangle::new((0, 0).into(), (LAYOUT_WIDTH, LAYOUT_HEIGHT).into());
        for &tile in layout {
            if !allow(tile) {
                continue;
            }
            let area = tile.area(picture, TileGaps::default()).to_f64();
            parts.push(Part {
                tile,
                group,
                area: Rectangle::new(
                    (
                        x + area.loc.x + PART_GAP / 2.0,
                        panel.loc.y + PADDING + area.loc.y + PART_GAP / 2.0,
                    )
                        .into(),
                    (area.size.w - PART_GAP, area.size.h - PART_GAP).into(),
                ),
                id: Id::new(),
                hover_lift: Animated::at(0.0),
            });
        }
        x += f64::from(LAYOUT_WIDTH) + SPACING;
    }
    parts
}

impl State {
    pub(crate) fn snap_layouts_hover(&mut self, point: Point<f64, Logical>) {
        let now = Instant::now();
        let quick = self
            .shell
            .desktop
            .animations
            .travel(Spring::QUICK)
            .critically_damped();
        if let Some(layouts) = &mut self.shell.snap_layouts {
            if layouts.holds(point, now) {
                let next = layouts.part_at(point).filter(|_| layouts.shown(now));
                if layouts.hovered != next {
                    layouts.hovered = next;
                    for (index, part) in layouts.parts.iter_mut().enumerate() {
                        let target = if next == Some(index) { 1.0 } else { 0.0 };
                        part.hover_lift = part.hover_lift.toward(target, quick, now);
                    }
                }
                return;
            }
            self.let_snap_layouts_go();
        }
        if !self.shell.desktop.behaviour.snap_layouts || self.locked() {
            return;
        }
        let Some((id, WindowButton::Maximize)) = self.titlebar_button_under(point) else {
            return;
        };
        let Some(window) = self.shell.window(id).filter(|window| !window.fullscreen()) else {
            return;
        };
        let can_maximize = self.can_maximize_window(window, None);
        if !can_maximize {
            return;
        }
        let look = &self.shell.desktop.look;
        let Some(button) = Titlebar::button_area(
            look,
            window.frame().size.w,
            can_maximize,
            WindowButton::Maximize,
        ) else {
            return;
        };
        let button = Rectangle::new(button.loc + window.location.to_f64(), button.size);
        let Some(output) = self.home_output(window) else {
            return;
        };
        let animations = self.shell.desktop.animations;
        let quick = animations.spring(Spring::QUICK);
        let Some(layouts) = SnapLayouts::new_filtered(
            id,
            output.clone(),
            button,
            now,
            (quick, animations.effective_style(), animations.reduced),
            |tile| self.can_tile_window(window, &output, tile),
        ) else {
            return;
        };
        self.shell.snap_layouts = Some(layouts);
        self.frame_at(now + SHOW_AFTER);
    }

    pub(crate) fn let_snap_layouts_go(&mut self) {
        let Some(mut layouts) = self.shell.snap_layouts.take() else {
            return;
        };
        let now = Instant::now();
        let quick = self.shell.desktop.animations.spring_calm(Spring::QUICK);
        if layouts.alpha(now) > 0.0 {
            layouts.fade = layouts.fade.toward(0.0, quick, now);
            self.shell.snap_layouts_leaving = Some(layouts);
        }
    }

    pub(crate) fn snap_layouts_press(&mut self, point: Point<f64, Logical>) -> bool {
        let Some(layouts) = self.shell.snap_layouts.as_ref() else {
            return false;
        };
        let on_panel = layouts.shown(Instant::now()) && layouts.panel.contains(point);
        let (window, output) = (layouts.window, layouts.output.clone());
        let tile = layouts
            .part_at(point)
            .map(|index| layouts.parts[index].tile);
        self.let_snap_layouts_go();
        if !on_panel {
            return false;
        }
        if let Some(tile) = tile {
            self.tile(window, &output, tile);
            self.focus(Some(window));
        }
        true
    }

    pub(crate) fn snap_layouts_under(&self, point: Point<f64, Logical>) -> bool {
        self.shell
            .snap_layouts
            .as_ref()
            .is_some_and(|layouts| layouts.shown(Instant::now()) && layouts.panel.contains(point))
    }
}

#[cfg(test)]
mod tests;
