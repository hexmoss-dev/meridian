use meridian_toolkit::{
    Align, Image, Insets, Side, Spring, View, Widget, WidgetInput, WidgetLayout, WidgetLook,
    WidgetMotion,
    annotate::{Beneath, placed},
    canvas::Color,
    empty, image, image_part, label, overlay,
    style::Tier,
    surface::{Anchor, KeyboardInteractivity, Layer, LayerOptions, Surface, WidgetMaterial, layer},
};

use super::{
    super::bars::{self, BAR_PAD_BOTTOM, BAR_PAD_SIDE, BAR_PAD_TOP},
    Area, Message, Mode, Tool,
    input::{Drag, Writing, handle_points},
    narrow,
};

const DIM: f32 = 0.45;
/// How far under the top bar the tool's bar hangs, as far as the cards that
/// open from the top bar do.
pub(super) const BAR_GAP: i32 = 8;
const PAINT_GAP: i32 = 10;
const HANDLE_RADIUS: f32 = 5.0;
const WHITE: Color = [1.0; 4];

impl Tool {
    pub(super) fn surfaces(
        &self,
        motion_style: meridian_motion::MotionStyle,
    ) -> Vec<Surface<Message>> {
        let mut surfaces: Vec<Surface<Message>> = (0..self.displays.len())
            .map(|index| self.display_surface(index))
            .collect();
        let main = &self.displays[self.main].output;
        let tool_bar = crate::motion::apply_pill_pose(
            bars::tool_bar(self),
            motion_style,
            crate::motion::SurfaceAnchor::Top,
            Spring::QUICK,
        );
        surfaces.push(
            layer(
                "screenshot-bar",
                LayerOptions::new()
                    .layer(Layer::Overlay)
                    .anchor(Anchor::Top)
                    .output(&main.name)
                    .namespace("screenshot-bar"),
                overlay![tool_bar],
            )
            .fading(Spring::QUICK),
        );
        if let Some(paint) = self.paint_bar(motion_style) {
            surfaces.push(paint);
        }
        surfaces
    }

    fn paint_bar(&self, motion_style: meridian_motion::MotionStyle) -> Option<Surface<Message>> {
        let chosen = self.chosen.as_ref().filter(|_| !self.video)?;
        if matches!(
            self.drag,
            Some(Drag::New { .. } | Drag::Move { .. } | Drag::Resize { .. })
        ) {
            return None;
        }
        let display = &self.displays[chosen.display];
        let around = chosen
            .alone
            .as_ref()
            .map_or(chosen.area, |alone| alone.place);
        let (width, height) = bars::PAINT_BAR_SIZE;
        let size = (
            width + 2 * BAR_PAD_SIDE,
            height + BAR_PAD_TOP + BAR_PAD_BOTTOM,
        );
        let (left, top) = paint_bar_place(around, size, display.size().0, display.room);
        let paint_bar = crate::motion::apply_pill_pose(
            bars::paint_bar(self),
            motion_style,
            crate::motion::SurfaceAnchor::Bottom,
            Spring::QUICK,
        );
        Some(
            layer(
                "screenshot-paint",
                LayerOptions::new()
                    .layer(Layer::Overlay)
                    .anchor(Anchor::Top | Anchor::Left)
                    .exclusive_zone(-1)
                    .margins([top, 0, 0, left])
                    .output(&display.output.name)
                    .namespace("screenshot-paint"),
                overlay![paint_bar],
            )
            .fading(Spring::QUICK),
        )
    }

    fn display_surface(&self, index: usize) -> Surface<Message> {
        let display = &self.displays[index];
        layer(
            ("screenshot", display.output.name.clone()),
            LayerOptions::new()
                .layer(Layer::Overlay)
                .anchor(Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right)
                .exclusive_zone(-1)
                .keyboard(if index == self.keyboard {
                    KeyboardInteractivity::Exclusive
                } else {
                    KeyboardInteractivity::None
                })
                .output(&display.output.name)
                .namespace("screenshot"),
            self.display_view(index),
        )
        .fading(Spring::QUICK)
    }

    fn display_view(&self, index: usize) -> View<Message> {
        let display = &self.displays[index];
        let picture = display.frozen.picture(self.pointer);
        let dim = || empty().background([0.0, 0.0, 0.0, DIM]);
        let mut shown = vec![image(picture), dim()];
        let chosen = self
            .chosen
            .as_ref()
            .filter(|chosen| chosen.display == index);
        let hovered = self
            .hovered
            .filter(|(at, _)| *at == index && self.chosen.is_none())
            .map(|(_, area)| area);
        let place = display.whole().rect().map(narrow);
        if let Some(alone) = chosen.and_then(|chosen| chosen.alone.as_ref()) {
            let [x, y, width, height] = alone.place.rect().map(narrow);
            shown.push(placed(image(&alone.picture).min_size(width, height), x, y));
            shown.push(self.marks_over(
                &alone.picture,
                alone.place.rect().map(narrow),
                alone.place,
            ));
        } else if let Some(area) = chosen.map(|chosen| chosen.area).or(hovered) {
            let scale = display.scale();
            let part = area.rect().map(|side| (side * scale) as f32);
            let [x, y, width, height] = area.rect().map(narrow);
            shown.push(placed(
                image_part(picture, (part[0], part[1], part[2], part[3]), 0)
                    .min_size(width, height)
                    .exact_radius(narrow(area.radius)),
                x,
                y,
            ));
            if chosen.is_some() {
                shown.push(self.marks_over(picture, place, area));
            }
            shown.push(placed(
                empty()
                    .min_size(width, height)
                    .exact_radius(narrow(area.radius))
                    .border(2.0, WHITE),
                x,
                y,
            ));
            if chosen.is_some() && self.mode == Mode::Selection {
                shown.extend(handles(&area));
                shown.push(size_label(&area, scale));
            }
        }
        if let Some(writing) = self
            .writing
            .as_ref()
            .filter(|writing| writing.display == index)
        {
            shown.push(writing_at(writing));
        }
        overlay(shown)
            .cursor(self.cursors[index].clone())
            .on_touch(move |touch| Some(Message::Touched(index, touch)))
            .on_pointer(move |at| Message::Pointed(index, at))
            .on_key(|keystroke| Some(Message::Key(keystroke.clone())))
            .focusable(true)
            .autofocus()
            .no_focus_ring()
            .into()
    }

    fn marks_over(&self, picture: &Image, place: [f32; 4], area: Area) -> View<Message> {
        let beneath = Beneath { picture, place };
        let origin = (narrow(area.x), narrow(area.y));
        let [x, y, width, height] = area.rect().map(narrow);
        placed(
            overlay(
                self.annotations
                    .visible_marks()
                    .map(|mark| mark.view(Some(&beneath), origin, (width, height))),
            )
            .min_size(width, height)
            .clip(),
            x,
            y,
        )
    }
}

fn writing_at(writing: &Writing) -> View<Message> {
    let (x, y) = (narrow(writing.at.0), narrow(writing.at.1));
    placed(
        empty()
            .min_size(1.0, 1.0)
            .popover(Side::Bottom, bars::text_field(&writing.text))
            .on_popover_dismissed(Message::StopWriting),
        x,
        y,
    )
}

fn handles(area: &Area) -> impl Iterator<Item = View<Message>> {
    handle_points(area).into_iter().map(|(_, (x, y))| {
        placed(
            empty()
                .min_size(HANDLE_RADIUS * 2.0, HANDLE_RADIUS * 2.0)
                .radius(HANDLE_RADIUS)
                .background(WHITE)
                .border(1.0, [0.0, 0.0, 0.0, 0.35]),
            narrow(x) - HANDLE_RADIUS,
            narrow(y) - HANDLE_RADIUS,
        )
    })
}

pub(super) fn size_label(area: &Area, scale: f64) -> View<Message> {
    const HEIGHT: f32 = 24.0;
    let text = format!(
        "{} × {}",
        (area.width * scale).round(),
        (area.height * scale).round()
    );
    let above = narrow(area.y) - HEIGHT - 6.0;
    let (left, top) = if above >= 0.0 {
        (narrow(area.x), above)
    } else {
        (narrow(area.x) + 6.0, narrow(area.y) + 6.0)
    };
    placed(
        overlay![label(text).margin(Insets {
            top: 3.0,
            right: 8.0,
            bottom: 3.0,
            left: 8.0,
        })]
        .min_size(0.0, HEIGHT)
        .radius(meridian_toolkit::style::control_radius(HEIGHT))
        .part(Tier::Bar)
        .fade_transition(Spring::QUICK)
        .key("size-label")
        .align(Align::Start, Align::Start),
        left,
        top,
    )
}

fn paint_bar_place(
    around: Area,
    (width, height): (i32, i32),
    display_width: f64,
    (room_top, room_bottom): (i32, i32),
) -> (i32, i32) {
    let middle = (around.x + around.width / 2.0) as i32;
    let left = (middle - width / 2).clamp(
        PAINT_GAP,
        (display_width as i32 - width - PAINT_GAP).max(PAINT_GAP),
    );
    let bottom = (around.y + around.height) as i32;
    let below = bottom + PAINT_GAP;
    let above = around.y as i32 - PAINT_GAP - height;
    let top = if below + height <= room_bottom - PAINT_GAP {
        below
    } else if above >= room_top + PAINT_GAP {
        above
    } else {
        (bottom.min(room_bottom) - height - PAINT_GAP).max(room_top + PAINT_GAP)
    };
    (left, top)
}
