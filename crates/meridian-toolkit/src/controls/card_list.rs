use meridian_motion::Spring;

use super::{cast, set_in};
use crate::paint;
use crate::view::{
    Length, Paint, View, WidgetAccess, WidgetLayout, WidgetLook, WidgetMotion, empty,
};
use crate::{IntoView, Widget};

pub(crate) const LIST_RADIUS: f32 = 12.0;

/// Rows of a list, from [`card_list`]: grouped in a flat, low-contrast block
/// on window ground with inset row dividers, set into glass with
/// [`CardList::on_glass`], or left directly on the background with
/// [`CardList::unboxed`].
#[must_use]
pub struct CardList<M> {
    column: View<M>,
    rows: Vec<View<M>>,
    on_glass: bool,
    unboxed: bool,
    animated: bool,
    radius: f32,
    max_height: Option<f32>,
}

/// `rows` grouped in a flat, low-contrast rounded block with full-bleed
/// dividers between rows. Boxed groups are the default, including inside
/// dialogs; call [`CardList::unboxed`] only for specific surfaces such as a
/// sidebar panel.
#[doc(alias = "grouped_list")]
#[track_caller]
pub fn card_list<M>(rows: impl IntoIterator<Item = impl IntoView<M>>) -> CardList<M> {
    CardList {
        column: crate::column(Vec::<View<M>>::new()).into(),
        rows: rows.into_iter().map(Into::into).collect(),
        on_glass: false,
        unboxed: false,
        animated: false,
        radius: LIST_RADIUS,
        max_height: None,
    }
}

impl<M> CardList<M> {
    /// Set into the glass of the part it is on, when the style has glass,
    /// a line between each row.
    pub fn on_glass(mut self) -> Self {
        self.on_glass = true;
        self
    }

    /// Leaves rows directly on the background without a block fill, rim, or
    /// row dividers. Boxed groups are preferred by default, including inside
    /// dialogs; use `unboxed` only for specific surfaces such as a sidebar
    /// panel.
    pub fn unboxed(mut self) -> Self {
        self.unboxed = true;
        self
    }

    /// Glides row insertions, removals, and reordering on [`Spring::SWIFT`]
    /// using fold/unfold clip transitions. Give dynamic rows stable keys so
    /// the toolkit matches surviving rows across updates.
    pub fn animated(mut self) -> Self {
        self.animated = true;
        self
    }

    /// How round its corners and the outer corners of its first and last
    /// rows are, or each row when unboxed.
    pub fn radius(mut self, radius: impl Into<Length>) -> Self {
        self.radius = radius.into().0;
        self
    }

    /// At most `max_height` tall, its rows scrolling inside its corners past
    /// that: a row half out of sight is cut as round as the list.
    pub fn scrolled(mut self, max_height: impl Into<Length>) -> Self {
        self.max_height = Some(max_height.into().0);
        self
    }
}

impl<M> From<CardList<M>> for View<M> {
    fn from(card_list: CardList<M>) -> Self {
        let CardList {
            mut column,
            rows,
            on_glass,
            unboxed,
            animated,
            radius,
            max_height,
        } = card_list;
        let boxed = !unboxed;
        let has_rows = !rows.is_empty();
        let bottom_row = rows.len().saturating_sub(1);
        let separator = if on_glass {
            Paint::styled(|style| {
                Paint::Color(if style.glass {
                    style.inset().rim
                } else {
                    style.list.separator
                })
            })
        } else {
            paint::LIST_SEPARATOR
        };
        let mut lined = Vec::new();
        for (at, mut row) in rows.into_iter().enumerate() {
            if !boxed && !on_glass {
                let mut item = row.radius(radius);
                if animated {
                    item = item.clip().animate(Spring::SWIFT).collapse_transition();
                }
                lined.push(item);
                continue;
            }
            let top = if at == 0 { radius } else { 0.0 };
            let bottom = if at == bottom_row { radius } else { 0.0 };
            if animated {
                let row_key = row.key.take();
                let mut parts: Vec<View<M>> = Vec::with_capacity(2);
                if at > 0 {
                    parts.push(
                        empty()
                            .min_size(0.0, 1.0)
                            .background(separator)
                            .hidden_from_access()
                            .key("sep"),
                    );
                }
                parts.push(row.radii([top, top, bottom, bottom]).key("row"));
                let mut item: View<M> = crate::column(parts)
                    .clip()
                    .animate(Spring::SWIFT)
                    .collapse_transition()
                    .into();
                item.key = row_key;
                lined.push(item);
                continue;
            }
            if at > 0 {
                lined.push(
                    empty()
                        .min_size(0.0, 1.0)
                        .background(separator)
                        .hidden_from_access(),
                );
            }
            // Each row's corners match the outer block for hover fills and focus rings.
            lined.push(row.radii([top, top, bottom, bottom]));
        }
        let rows = View::from(crate::column(lined));
        column.kind = match max_height {
            Some(most) => {
                let corner = crate::view::CornerClearance::Scaled(radius);
                View::from(crate::column([crate::scroll(crate::Axis::Down, rows)
                    .bar_ends_with_corners((0.0, corner), (0.0, corner))
                    .max_content_size(most)]))
                .kind
            }
            None => rows.kind,
        };
        column.radius(radius).clip().styled(move |look, style| {
            if on_glass && style.glass {
                set_in(look, style, true, style.controls(true).fill);
            } else if boxed && has_rows {
                look.fill = Some(style.list.background.into());
                look.border = Some((1.0, style.card.rim.into()));
                if style.shadows_enabled {
                    look.box_shadow = Some(cast(style.list.shadow));
                }
            }
        })
    }
}

impl<M> IntoView<M> for CardList<M> {}

impl<M> Widget for CardList<M> {
    type Message = M;

    fn with_view(self, change: impl FnOnce(View<M>) -> View<M>) -> Self {
        Self {
            column: change(self.column),
            ..self
        }
    }
}
