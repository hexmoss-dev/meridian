//! A form: each row's title at its start and its control at its end. A
//! control that stretches, as a slider or a field does, is as wide as every
//! other such control, so that they line up from row to row; while one of
//! them has no room beside its title, all of them go under their titles.

use meridian_text::Typesetter;

use super::{largest, offset};
use crate::{
    rows::ROW_SPACING,
    tree::{Fitted, How, Node, Place, Shown},
    view::{Align, Axis},
};

pub(crate) const CONTROL_WIDTH: f32 = 280.0;
pub(crate) const STACKED_GAP: f32 = 6.0;
const TRAILING_LABEL_MIN: f32 = 160.0;
const SUBTITLE_LABEL_MIN: f32 = 160.0;
// Switches and single icon buttons stay inline beside their label while the
// longest title word fits.
const COMPACT_CONTROL: f32 = meridian_style::Density::Comfortable.metrics().large_button;

impl<M> Node<M> {
    pub(super) fn measure_form(
        &mut self,
        axis: Axis,
        for_size: Option<f32>,
        typesetter: &mut Typesetter,
    ) -> (f32, f32) {
        let Shown::Form(fitted) = self.shown else {
            return (0.0, 0.0);
        };
        match fitted {
            Fitted::Form { most, .. } if axis == Axis::Across => {
                let least = (self.children.iter_mut())
                    .map(|child| child.measure(axis, None, typesetter).0)
                    .fold(0.0, f32::max);
                (least, most.max(least))
            }
            Fitted::Form { .. } => {
                let for_size = for_size.map(|width| self.fit_form(width, typesetter));
                self.children
                    .iter_mut()
                    .map(|child| child.measure(axis, for_size, typesetter))
                    .fold((0.0, 0.0), largest)
            }
            Fitted::Row { how } => {
                let (title_least, title_natural) =
                    self.children[0].measure(Axis::Across, None, typesetter);
                let (control_least, control_wanted) = wanted(&mut self.children[1], typesetter);
                match (axis, how) {
                    (Axis::Across, How::Trailing) => (
                        title_least + ROW_SPACING + control_least,
                        title_natural + ROW_SPACING + control_wanted,
                    ),
                    (Axis::Across, How::Stacked) => (
                        title_least.max(control_least),
                        title_natural.max(control_wanted),
                    ),
                    (Axis::Down, _) => {
                        let height = self.lay_out_row(for_size, 0.0, typesetter).height;
                        (height, height)
                    }
                }
            }
        }
    }

    pub(super) fn allocate_form(&mut self, whole: Place, typesetter: &mut Typesetter) {
        let Shown::Form(fitted) = self.shown else {
            return;
        };
        match fitted {
            Fitted::Form { .. } => {
                let width = self.fit_form(whole.width, typesetter);
                for child in &mut self.children {
                    child.allocate(Place { width, ..whole }, typesetter);
                }
            }
            Fitted::Row { .. } => {
                let laid = self.lay_out_row(Some(whole.width), whole.height, typesetter);
                for (child, place) in self.children.iter_mut().zip(laid.places) {
                    let place = Place {
                        x: whole.x + place.x,
                        y: whole.y + place.y,
                        ..place
                    };
                    child.allocate(place, typesetter);
                }
            }
        }
    }

    fn lay_out_row(
        &mut self,
        width: Option<f32>,
        given: f32,
        typesetter: &mut Typesetter,
    ) -> LaidRow {
        let Shown::Form(Fitted::Row { how }) = self.shown else {
            return LaidRow::default();
        };
        let (title, rest) = self.children.split_at_mut(1);
        let (title, (control, subtitle)) = (&mut title[0], rest.split_at_mut(1));
        let (control, subtitle) = (&mut control[0], subtitle.first_mut());
        let width = width.unwrap_or(f32::INFINITY);
        let (title_width, control_x, control_width) =
            row_widths(title, control, how, width, typesetter);
        let finite = |size: f32| size.is_finite().then_some(size);
        let title_height = title.measure(Axis::Down, finite(title_width), typesetter).1;
        let control_height = control
            .measure(Axis::Down, finite(control_width), typesetter)
            .1;
        let subtitle_height = subtitle.map_or(0.0, |subtitle| {
            subtitle
                .measure(Axis::Down, finite(title_width), typesetter)
                .1
        });
        let mut places = Vec::with_capacity(3);
        let height = match how {
            // The title and subtitle as one, in the middle beside the
            // control.
            How::Trailing => {
                let titles = title_height + subtitle_height;
                let height = titles.max(control_height).max(given);
                let top = ((height - titles) / 2.0).floor();
                places.push(Place {
                    x: 0.0,
                    y: top,
                    width: title_width,
                    height: title_height,
                });
                places.push(Place {
                    x: control_x,
                    y: 0.0,
                    width: control_width,
                    height,
                });
                places.push(Place {
                    x: 0.0,
                    y: top + title_height,
                    width: title_width,
                    height: subtitle_height,
                });
                height
            }
            How::Stacked => {
                let under = title_height + subtitle_height + STACKED_GAP;
                let height = (under + control_height).max(given);
                places.push(Place {
                    x: 0.0,
                    y: 0.0,
                    width: title_width,
                    height: title_height,
                });
                places.push(Place {
                    x: control_x,
                    y: under,
                    width: control_width,
                    height: height - under,
                });
                places.push(Place {
                    x: 0.0,
                    y: title_height,
                    width: title_width,
                    height: subtitle_height,
                });
                height
            }
        };
        LaidRow { places, height }
    }

    fn fit_form(&mut self, width: f32, typesetter: &mut Typesetter) -> f32 {
        let Shown::Form(Fitted::Form { most, .. }) = self.shown else {
            return width;
        };
        let laid = width.min(most);
        let mut beside = true;
        for child in &mut self.children {
            child.weigh(laid, &mut beside, typesetter);
        }
        let how = if beside { How::Trailing } else { How::Stacked };
        let mut rows_key = 0xcbf2_9ce4_8422_2325_u64;
        mix_how(&mut rows_key, how);
        for child in &mut self.children {
            child.fit(how, laid, &mut rows_key, typesetter);
        }
        if let Shown::Form(Fitted::Form { rows_key: slot, .. }) = &mut self.shown {
            *slot = rows_key;
        }
        laid
    }

    /// Leaves `beside` false when a row in it, in `room` less the margins
    /// and padding round the row, has no room for a control that stretches
    /// beside a readable title and subtitle column.
    fn weigh(&mut self, room: f32, beside: &mut bool, typesetter: &mut Typesetter) {
        let room =
            room - self.layout.margin.along(Axis::Across) - self.layout.padding.along(Axis::Across);
        match self.shown {
            // A form in it fits its own rows.
            Shown::Form(Fitted::Form { .. }) => {}
            Shown::Form(Fitted::Row { .. }) => {
                if self.children[1].expands(Axis::Across) {
                    let label = trailing_label_min(&mut self.children, typesetter);
                    let control = wanted(&mut self.children[1], typesetter).1;
                    *beside &= label + ROW_SPACING + control <= room;
                }
            }
            _ => {
                let Self {
                    shown, children, ..
                } = self;
                for child in children.iter_mut().filter(|child| shown.shows(child)) {
                    child.weigh(room, beside, typesetter);
                }
            }
        }
    }

    /// Tells the rows in it that their controls go as `how` says, stacking
    /// non-expanding controls when their natural width leaves less than a
    /// readable label column beside them. True when that changed anything in
    /// it, which is then measured and laid out again.
    fn fit(
        &mut self,
        how: How,
        room: f32,
        rows_key: &mut u64,
        typesetter: &mut Typesetter,
    ) -> bool {
        let room =
            room - self.layout.margin.along(Axis::Across) - self.layout.padding.along(Axis::Across);
        let mut changed = match &mut self.shown {
            Shown::Form(Fitted::Form { .. }) => return false,
            Shown::Form(Fitted::Row { how: was }) => {
                let how = if self.children[1].expands(Axis::Across) {
                    how
                } else {
                    fit_non_expanding(&mut self.children, room, typesetter)
                };
                mix_how(rows_key, how);
                let changed = *was != how;
                *was = how;
                changed
            }
            _ => false,
        };
        if !matches!(self.shown, Shown::Form(Fitted::Row { .. })) {
            for child in &mut self.children {
                changed |= child.fit(how, room, rows_key, typesetter);
            }
        }
        if changed {
            self.measured.clear();
            self.laid_in = None;
        }
        changed
    }
}

fn mix_how(hash: &mut u64, how: How) {
    let tag = match how {
        How::Trailing => 1_u64,
        How::Stacked => 2_u64,
    };
    *hash = (*hash ^ tag).wrapping_mul(0x0100_0000_01b3);
}

fn fit_non_expanding<M>(children: &mut [Node<M>], room: f32, typesetter: &mut Typesetter) -> How {
    let control = wanted(&mut children[1], typesetter).1;
    let label = if control <= COMPACT_CONTROL {
        children[0].measure(Axis::Across, None, typesetter).0
    } else {
        trailing_label_min(children, typesetter)
    };
    if label + ROW_SPACING + control <= room {
        How::Trailing
    } else {
        How::Stacked
    }
}

fn trailing_label_min<M>(children: &mut [Node<M>], typesetter: &mut Typesetter) -> f32 {
    let (title_least, title_natural) = children[0].measure(Axis::Across, None, typesetter);
    let mut min_width = title_least.max(title_natural.min(TRAILING_LABEL_MIN));
    if let Some(subtitle) = children.get_mut(2) {
        let (sub_least, sub_natural) = subtitle.measure(Axis::Across, None, typesetter);
        if sub_natural > 0.0 {
            min_width = min_width
                .max(sub_least)
                .max(sub_natural.min(SUBTITLE_LABEL_MIN));
        }
    }
    min_width
}

/// The least width of a row's `control`, and the width it takes at the
/// row's end with room to spare: for one that stretches, [`CONTROL_WIDTH`]
/// for what stretches in it and any leading sibling before it (such as a
/// mute button before a slider), while trailing siblings stay within
/// [`CONTROL_WIDTH`]; otherwise its own.
fn wanted<M>(control: &mut Node<M>, typesetter: &mut Typesetter) -> (f32, f32) {
    let (least, natural) = control.measure(Axis::Across, None, typesetter);
    if !control.expands(Axis::Across) {
        return (least, natural);
    }
    let width = control
        .grows_to(Axis::Across, None, typesetter)
        .unwrap_or_else(|| CONTROL_WIDTH + before_stretch(control, typesetter));
    (least, width.max(natural))
}

fn before_stretch<M>(control: &mut Node<M>, typesetter: &mut Typesetter) -> f32 {
    let Shown::Boxed {
        axis: Axis::Across,
        spacing,
        ..
    } = control.shown
    else {
        return 0.0;
    };
    let mut width = 0.0;
    let Node {
        shown, children, ..
    } = control;
    for (count, child) in children
        .iter_mut()
        .filter(|child| shown.shows(child))
        .enumerate()
    {
        if child.expands(Axis::Across) {
            return if count > 0 {
                width + spacing * count as f32
            } else {
                0.0
            };
        }
        width += child.measure(Axis::Across, None, typesetter).1;
    }
    0.0
}

fn row_widths<M>(
    title: &mut Node<M>,
    control: &mut Node<M>,
    how: How,
    width: f32,
    typesetter: &mut Typesetter,
) -> (f32, f32, f32) {
    let (control_least, control_wanted) = wanted(control, typesetter);
    match how {
        How::Trailing => {
            let (title_least, title_natural) = title.measure(Axis::Across, None, typesetter);
            let title_room = if control.expands(Axis::Across) {
                title_least
            } else {
                title_natural
            };
            let control_width = control_wanted
                .min(width - ROW_SPACING - title_room)
                .max(control_least)
                .min(width);
            let title_width = (width - control_width - ROW_SPACING).max(0.0);
            (title_width, width - control_width, control_width)
        }
        How::Stacked => {
            let natural = control.measure(Axis::Across, None, typesetter).1;
            let most = control.grows_to(Axis::Across, None, typesetter);
            let control_width = most.map_or(width, |most| width.min(most.max(natural)));
            let align = if control.expands(Axis::Across) && most.is_some() {
                Align::End
            } else {
                control.layout.align[0]
            };
            let control_x = if width.is_finite() {
                offset(align, (width - control_width).max(0.0))
            } else {
                0.0
            };
            (width, control_x, control_width)
        }
    }
}

#[derive(Default)]
struct LaidRow {
    places: Vec<Place>,
    height: f32,
}

#[cfg(test)]
#[expect(
    clippy::allow_attributes,
    reason = "float_cmp in tests differs across clippy versions"
)]
#[allow(
    clippy::float_cmp,
    reason = "layout on whole pixels gives exact places"
)]
mod tests;
