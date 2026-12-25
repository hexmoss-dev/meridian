//! Menu item data model, message mapping, and width-fitting helpers.

use meridian_style::Color;

use super::{CHECK, ITEM_SIDES, PADDING, SPACING, SWATCH};
use crate::view::{IntoView, Length, Sink, View};

/// An item of a menu, telling its message as it is pressed.
#[must_use]
pub struct MenuItem<M> {
    pub(super) label: String,
    pub(super) pressed: Sink<M>,
    pub(super) check: Option<bool>,
    pub(super) swatch: Option<Color>,
    pub(super) widest: Option<f32>,
    pub(super) opens: bool,
    pub(super) submenu: Option<Vec<Vec<MenuItem<M>>>>,
    pub(super) inline_submenu: bool,
    pub(super) leading: Option<View<M>>,
    pub(super) shortcut: Option<String>,
    pub(super) enabled: bool,
    pub(super) heading: bool,
    pub(super) destructive: bool,
    pub(super) strip: Option<Vec<MenuItem<M>>>,
}

impl<M> MenuItem<M> {
    /// Transforms the message produced by this item and any nested submenu or
    /// strip items using `told`.
    pub fn map<N: 'static, F: Fn(M) -> N + 'static>(self, told: F) -> MenuItem<N>
    where
        M: 'static,
    {
        let meta = crate::view::MapperMeta::of::<F>();
        let told: std::rc::Rc<dyn Fn(M) -> N> = std::rc::Rc::new(told);
        self.mapped_meta(&told, meta)
    }

    pub(crate) fn mapped_meta<N: 'static>(
        self,
        told: &std::rc::Rc<dyn Fn(M) -> N>,
        meta: crate::view::MapperMeta,
    ) -> MenuItem<N>
    where
        M: 'static,
    {
        MenuItem {
            label: self.label,
            pressed: match self.pressed {
                Sink::Tell(message) => Sink::Tell(told(message)),
                Sink::Run(run) => Sink::Run(run),
            },
            check: self.check,
            swatch: self.swatch,
            widest: self.widest,
            opens: self.opens,
            submenu: self.submenu.map(|sections| {
                sections
                    .into_iter()
                    .map(|items| {
                        items
                            .into_iter()
                            .map(|item| item.mapped_meta(told, meta))
                            .collect()
                    })
                    .collect()
            }),
            inline_submenu: self.inline_submenu,
            leading: self.leading.map(|view| view.mapped_meta(told, meta)),
            shortcut: self.shortcut,
            enabled: self.enabled,
            heading: self.heading,
            destructive: self.destructive,
            strip: self.strip.map(|items| {
                items
                    .into_iter()
                    .map(|item| item.mapped_meta(told, meta))
                    .collect()
            }),
        }
    }

    /// Creates a menu item labeled `label` that sends `pressed` when activated.
    pub fn new(label: impl Into<String>, pressed: M) -> Self {
        Self::with_sink(label, Sink::Tell(pressed))
    }

    /// Creates a non-interactive dimmed menu item labeled `label`.
    pub fn disabled(label: impl Into<String>) -> Self {
        Self::with_sink(label, Sink::Run(std::rc::Rc::new(|| {}))).enabled(false)
    }

    /// A non-interactive dimmed section heading inside a menu, skipped by
    /// keyboard focus and pointer clicks.
    pub fn heading(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            pressed: Sink::Run(std::rc::Rc::new(|| {})),
            check: None,
            swatch: None,
            widest: None,
            opens: false,
            submenu: None,
            inline_submenu: false,
            leading: None,
            shortcut: None,
            enabled: false,
            heading: true,
            destructive: false,
            strip: None,
        }
    }

    /// A compact horizontal strip of items (such as emoji reactions or icon
    /// actions) rendered side-by-side inside a menu section.
    pub fn strip(items: impl IntoIterator<Item = MenuItem<M>>) -> Self {
        Self {
            label: String::new(),
            pressed: Sink::Run(std::rc::Rc::new(|| {})),
            check: None,
            swatch: None,
            widest: None,
            opens: false,
            submenu: None,
            inline_submenu: false,
            leading: None,
            shortcut: None,
            enabled: true,
            heading: false,
            destructive: false,
            strip: Some(items.into_iter().collect()),
        }
    }

    /// An item that opens a submenu of `sections` as a cascading child popup
    /// beside the item (or in place while the app is used by touch) without
    /// requiring submenu state in the component.
    pub fn submenu(
        label: impl Into<String>,
        sections: impl IntoIterator<Item = impl IntoIterator<Item = MenuItem<M>>>,
    ) -> Self {
        Self {
            label: label.into(),
            pressed: Sink::Run(std::rc::Rc::new(|| {})),
            check: None,
            swatch: None,
            widest: None,
            opens: true,
            submenu: Some(
                sections
                    .into_iter()
                    .map(|section| section.into_iter().collect())
                    .collect(),
            ),
            inline_submenu: false,
            leading: None,
            shortcut: None,
            enabled: true,
            heading: false,
            destructive: false,
            strip: None,
        }
    }

    /// An item that opens a submenu of `sections` in place inside the same
    /// menu card with a back row at its top.
    pub fn inline_submenu(
        label: impl Into<String>,
        sections: impl IntoIterator<Item = impl IntoIterator<Item = MenuItem<M>>>,
    ) -> Self {
        Self {
            inline_submenu: true,
            ..Self::submenu(label, sections)
        }
    }

    pub(crate) fn with_sink(label: impl Into<String>, pressed: Sink<M>) -> Self {
        Self {
            label: label.into(),
            pressed,
            check: None,
            swatch: None,
            widest: None,
            opens: false,
            submenu: None,
            inline_submenu: false,
            leading: None,
            shortcut: None,
            enabled: true,
            heading: false,
            destructive: false,
            strip: None,
        }
    }

    /// Returns the item's display label.
    pub fn label(&self) -> &str {
        &self.label
    }

    /// Reports whether the item is interactive.
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// A toggle, marked while `on`.
    pub fn checked(mut self, on: bool) -> Self {
        self.check = Some(on);
        self
    }

    /// A leading color dot shown before the label.
    pub fn swatch(mut self, color: Color) -> Self {
        self.swatch = Some(color);
        self
    }

    /// A custom leading view shown before the label.
    pub fn leading(mut self, view: impl IntoView<M>) -> Self {
        self.leading = Some(view.into());
        self
    }

    /// Displays a dimmed keyboard shortcut hint at the trailing end of the item
    /// (parsed as an accelerator such as `"<Control>c"` when valid, or shown
    /// verbatim otherwise).
    pub fn shortcut(mut self, accelerator: impl Into<String>) -> Self {
        self.shortcut = Some(accelerator.into());
        self
    }

    /// One opening a submenu in the menu's place, as Right does while it
    /// has the focus: an arrow at its end says so.
    pub fn opens_submenu(mut self) -> Self {
        self.opens = true;
        self
    }

    /// Its label cut short with an ellipsis past `width`, as a long
    /// window title is.
    pub fn cut_short(mut self, width: impl Into<Length>) -> Self {
        self.widest = Some(width.into().0);
        self
    }

    /// Shown dimmed and not pressed while not `enabled`.
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Marks the item as destructive, coloring its label in destructive red.
    pub fn destructive(mut self) -> Self {
        self.destructive = true;
        self
    }
}

/// `sections` with their labels cut short for a menu of them to be no
/// wider than `width`.
pub fn fitted<M>(
    width: impl Into<Length>,
    sections: impl IntoIterator<Item = impl IntoIterator<Item = MenuItem<M>>>,
) -> Vec<Vec<MenuItem<M>>> {
    let width = width.into().0;
    let sections: Vec<Vec<MenuItem<M>>> = sections
        .into_iter()
        .map(|section| section.into_iter().collect())
        .collect();
    let items = || sections.iter().flatten();
    let mut room = width - 2.0 * (PADDING + ITEM_SIDES);
    if items().any(|item| item.check == Some(true)) {
        room -= CHECK + SPACING;
    }
    if items().any(|item| item.swatch.is_some()) {
        room -= SWATCH + SPACING;
    }
    if items().any(|item| item.opens) {
        room -= CHECK + SPACING;
    }
    sections
        .into_iter()
        .map(|items| {
            items
                .into_iter()
                .map(|mut item| {
                    if item.strip.is_some() {
                        return item;
                    }
                    item.submenu = item.submenu.map(|sub| fitted(width, sub));
                    item.cut_short(room)
                })
                .collect()
        })
        .collect()
}
