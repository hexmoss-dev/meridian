//! Retained widget kinds (`Shown`), form fitting, centred fit, and text cache.

use meridian_motion::Spring;
use meridian_text::{Font, Set};

use super::{Lazy, LazyRows, Node, Scrolled, SidePanel};
use crate::{
    entry::Field,
    view::{Axis, Icon, Key, Label, Path, Pictured},
};

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct CentredFit {
    pub(crate) middle_available: f32,
    pub(crate) middle_natural: f32,
    pub(crate) told: Option<(u32, u32)>,
}

pub(crate) enum Shown<M> {
    Boxed {
        axis: Axis,
        spacing: f32,
        homogeneous: bool,
    },
    Overlay,
    SidePanel(SidePanel),
    Centred(CentredFit),
    Grid {
        spacing: [f32; 2],
        homogeneous: [bool; 2],
    },
    Columns {
        count: usize,
        spacing: [f32; 2],
    },
    Wrap {
        spacing: [f32; 2],
        item_width: Option<(f32, f32)>,
    },
    Stack {
        shown: Key,
        narrow: Option<f32>,
        fits: bool,
        owned: bool,
        size_to_active: bool,
        crossfade: Option<Spring>,
        slide: Option<(Spring, Axis)>,
    },
    Scroll(Box<Scrolled>),
    LazyGrid(Box<Lazy<M>>),
    LazyList(Box<LazyRows<M>>),
    Label(Box<Text>),
    Icon(Icon),
    Picture(Pictured),
    Spinner,
    Path(Path),
    Levels(Box<crate::levels::LevelsSpec>),
    CodeEditor(Box<crate::code_editor::CodeEditorNode<M>>),
    RichText(Box<crate::rich_text::RichTextNode<M>>),
    Marquee(f32),
    Entry(Box<Field>),
    Empty,
    Form(Fitted),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Fitted {
    Form { most: f32, rows_key: u64 },
    Row { how: How },
}

impl Fitted {
    pub(crate) fn same_part(self, other: Self) -> bool {
        match (self, other) {
            (Self::Form { most, .. }, Self::Form { most: other, .. }) => {
                most.to_bits() == other.to_bits()
            }
            (Self::Row { .. }, Self::Row { .. }) => true,
            _ => false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum How {
    #[default]
    Trailing,
    Stacked,
}

impl<M> Shown<M> {
    pub(crate) fn shows(&self, child: &Node<M>) -> bool {
        match self {
            _ if child.left_out => false,
            Self::Stack { shown, .. } => child.key == Some(*shown),
            _ => true,
        }
    }

    pub(in crate::tree) fn lays_out_as(&self, other: &Self) -> bool {
        let pair = |v: [f32; 2]| [v[0].to_bits(), v[1].to_bits()];
        match (self, other) {
            (
                Self::Boxed {
                    axis,
                    spacing,
                    homogeneous,
                },
                Self::Boxed {
                    axis: other_axis,
                    spacing: other_spacing,
                    homogeneous: other_homogeneous,
                },
            ) => {
                axis == other_axis
                    && spacing.to_bits() == other_spacing.to_bits()
                    && homogeneous == other_homogeneous
            }
            (
                Self::Grid {
                    spacing,
                    homogeneous,
                },
                Self::Grid {
                    spacing: other_spacing,
                    homogeneous: other_homogeneous,
                },
            ) => pair(*spacing) == pair(*other_spacing) && homogeneous == other_homogeneous,
            (
                Self::Columns { count, spacing },
                Self::Columns {
                    count: other_count,
                    spacing: other_spacing,
                },
            ) => count == other_count && pair(*spacing) == pair(*other_spacing),
            (
                Self::Wrap {
                    spacing,
                    item_width,
                },
                Self::Wrap {
                    spacing: other_spacing,
                    item_width: other_item_width,
                },
            ) => {
                pair(*spacing) == pair(*other_spacing)
                    && item_width.map(|(a, b)| (a.to_bits(), b.to_bits()))
                        == other_item_width.map(|(a, b)| (a.to_bits(), b.to_bits()))
            }
            (Self::Icon(icon), Self::Icon(other)) => icon.size.to_bits() == other.size.to_bits(),
            (Self::Scroll(scrolled), Self::Scroll(other)) => scrolled.axis == other.axis,
            (Self::Marquee(widest), Self::Marquee(other)) => widest.to_bits() == other.to_bits(),
            (Self::LazyGrid(lazy), Self::LazyGrid(other)) => lazy.lays_out_as(other),
            (Self::LazyList(lazy), Self::LazyList(other)) => lazy.lays_out_as(other),
            (
                Self::Stack {
                    narrow,
                    fits,
                    owned,
                    size_to_active,
                    ..
                },
                Self::Stack {
                    narrow: other,
                    fits: other_fits,
                    owned: other_owned,
                    size_to_active: other_size_to_active,
                    ..
                },
            ) => {
                narrow.map(f32::to_bits) == other.map(f32::to_bits)
                    && fits == other_fits
                    && owned == other_owned
                    && size_to_active == other_size_to_active
            }
            (Self::Overlay, Self::Overlay)
            | (Self::Centred(_), Self::Centred(_))
            | (Self::Entry(_), Self::Entry(_))
            | (Self::Spinner, Self::Spinner)
            | (Self::Path(_), Self::Path(_))
            | (Self::Levels(_), Self::Levels(_))
            | (Self::CodeEditor(_), Self::CodeEditor(_))
            | (Self::Empty, Self::Empty) => true,
            (Self::SidePanel(a), Self::SidePanel(b)) => a.lays_out_as(*b),
            (Self::Picture(a), Self::Picture(b)) => a.intrinsic_size() == b.intrinsic_size(),
            (Self::Form(fitted), Self::Form(other)) => fitted.same_part(*other),
            _ => false,
        }
    }

    pub(in crate::tree) fn drawn_as(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Boxed { .. }, Self::Boxed { .. })
            | (Self::Overlay, Self::Overlay)
            | (Self::SidePanel(_), Self::SidePanel(_))
            | (Self::Centred(_), Self::Centred(_))
            | (Self::Grid { .. }, Self::Grid { .. })
            | (Self::Columns { .. }, Self::Columns { .. })
            | (Self::Wrap { .. }, Self::Wrap { .. })
            | (Self::Empty, Self::Empty) => true,
            (Self::Icon(a), Self::Icon(b)) => a == b,
            (Self::Picture(a), Self::Picture(b)) => a == b,
            (Self::Path(a), Self::Path(b)) => a == b,
            (Self::Levels(a), Self::Levels(b)) => a == b,
            (
                Self::Stack {
                    shown: a,
                    crossfade: ca,
                    ..
                },
                Self::Stack {
                    shown: b,
                    crossfade: cb,
                    ..
                },
            ) => a == b && ca == cb,
            _ => false,
        }
    }
}

pub(crate) struct Text {
    pub(crate) label: Label,
    pub(crate) font: Font,
    pub(crate) whole: Option<Set>,
    pub(crate) fitted: Option<(f32, Set)>,
    pub(crate) selection: Option<(usize, usize)>,
}
