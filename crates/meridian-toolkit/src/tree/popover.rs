//! Popover, context menu, and tooltip attachment lifecycle on [`Node`].

use std::{cell::RefCell, rc::Rc};

use meridian_canvas::NodeId;
use meridian_style::Style;

use super::Node;
use crate::view::{PopoverOptions, Side, View};

pub(crate) type PopoverStyler<'a, M> = &'a dyn Fn(Option<NodeId>, &mut View<M>);

const TOOLTIP_GAP: f32 = 4.0;

pub(crate) struct Popover<M> {
    pub(crate) side: Side,
    pub(crate) options: PopoverOptions<M>,
    pub(crate) root: Node<M>,
    /// Taken from it since it was last drawn.
    pub(crate) gone: Vec<Node<M>>,
    /// The keyboard opened it, so the focus on it shows from the start.
    pub(crate) keyed: bool,
    pub(crate) at: Option<(f32, f32)>,
    pub(crate) lazy: bool,
    pub(crate) builtin_text: bool,
    pub(crate) styled_with: Option<Box<Style>>,
    pub(crate) touch_finger: Option<crate::view::Finger>,
    pub(crate) touch_inline: bool,
}

impl<M> Popover<M> {
    fn new(
        popover: crate::view::Popover<M>,
        options: PopoverOptions<M>,
        styler: Option<PopoverStyler<'_, M>>,
    ) -> Box<Self> {
        let mut root = Node::new_with_popover_styler(*popover.root, styler);
        root.arrived();
        Box::new(Self {
            side: popover.side,
            options,
            root,
            gone: Vec::new(),
            keyed: false,
            at: None,
            lazy: false,
            builtin_text: false,
            styled_with: None,
            touch_finger: None,
            touch_inline: false,
        })
    }

    fn lazy_owned(
        side: Side,
        view: View<M>,
        dismissed: Option<M>,
        keyed: bool,
        touch_inline: bool,
    ) -> Box<Self> {
        let mut root = Node::new(view);
        root.arrived();
        Box::new(Self {
            side,
            options: PopoverOptions {
                owned: true,
                dismissed,
                ..PopoverOptions::default()
            },
            root,
            gone: Vec::new(),
            keyed,
            at: None,
            lazy: true,
            builtin_text: false,
            styled_with: None,
            touch_finger: None,
            touch_inline,
        })
    }

    pub(crate) fn context_menu(
        view: View<M>,
        at: (f32, f32),
        keyed: bool,
        touch: Option<crate::view::Finger>,
        builtin_text: bool,
    ) -> Box<Self> {
        let mut root = Node::new(view);
        root.arrived();
        Box::new(Self {
            side: Side::Bottom,
            options: PopoverOptions {
                offset: crate::menu::from_point_for(touch.is_some()),
                align: crate::view::Align::Start,
                owned: true,
                pointer: true,
                ..PopoverOptions::default()
            },
            root,
            gone: Vec::new(),
            keyed,
            at: Some(at),
            lazy: true,
            builtin_text,
            styled_with: None,
            touch_finger: touch,
            touch_inline: touch.is_some(),
        })
    }

    pub(crate) fn tooltip(view: View<M>) -> Box<Self> {
        Box::new(Self {
            side: Side::Bottom,
            options: PopoverOptions {
                gap: TOOLTIP_GAP,
                passive: true,
                ..PopoverOptions::default()
            },
            root: Node::new(view),
            gone: Vec::new(),
            keyed: false,
            at: None,
            lazy: false,
            builtin_text: false,
            styled_with: None,
            touch_finger: None,
            touch_inline: false,
        })
    }

    pub(crate) fn with_style(mut self: Box<Self>, style: Option<&Style>) -> Box<Self> {
        self.styled_with = style.copied().map(Box::new);
        self
    }
}

impl<M> Node<M> {
    /// Takes on `popover`, open or closed as it is now when the toolkit
    /// opens and closes it, open otherwise.
    pub(in crate::tree) fn repopover(
        &mut self,
        popover: Option<crate::view::Popover<M>>,
        options: Option<Box<PopoverOptions<M>>>,
        styler: Option<PopoverStyler<'_, M>>,
    ) {
        let Some(mut new) = popover else {
            let keep_lazy = self.popover.as_ref().is_some_and(|open| {
                open.lazy
                    && (open.builtin_text
                        || self
                            .handlers
                            .get()
                            .is_some_and(|h| h.context_menu.is_some() || h.lazy_popover.is_some()))
            });
            if !keep_lazy {
                self.popover = None;
            }
            self.closed_popover = None;
            return;
        };
        if !new.styled
            && let Some(style_popover) = styler
        {
            let anchor = self.sent.group.as_ref().map(|(id, _)| *id);
            style_popover(anchor, &mut new.root);
            new.styled = true;
        }
        let options = options.map_or_else(PopoverOptions::default, |options| *options);
        if !options.owned {
            self.closed_popover = None;
        } else if self
            .popover
            .as_ref()
            .is_some_and(|open| !open.options.owned || open.lazy)
        {
            self.popover = None;
        }
        let slot = if self.popover.is_some() || !options.owned {
            &mut self.popover
        } else {
            &mut self.closed_popover
        };
        match slot {
            Some(popover) => {
                popover.side = new.side;
                popover.options = options;
                popover
                    .root
                    .update_with_popover_styler(*new.root, &mut popover.gone, styler);
            }
            None => *slot = Some(Popover::new(new, options, styler)),
        }
    }

    /// Rebuilds an already-open lazy popover or context menu at `anchor` in
    /// `style` (used when dynamic shell glass polarity flips while open).
    pub(crate) fn restyle_lazy_popover(
        &mut self,
        anchor: NodeId,
        style: &Style,
        text_actions: &Rc<RefCell<Vec<(NodeId, crate::focus::TextAction)>>>,
    ) -> bool
    where
        M: Clone + 'static,
    {
        if crate::input::id_of(self) == Some(anchor) {
            let Some((builtin_text, touch_inline)) = self
                .popover
                .as_ref()
                .filter(|open| open.lazy)
                .map(|open| (open.builtin_text, open.touch_inline))
            else {
                return false;
            };
            let rebuilt = crate::density::with_style(style, || {
                let inline = touch_inline || style.inline_submenus;
                crate::density::with_inline_submenus(inline, || {
                    if builtin_text {
                        crate::focus::text_capabilities(self, anchor).map(|caps| {
                            let mut view =
                                crate::focus::build_text_context_menu(caps, anchor, text_actions);
                            view.in_style(style);
                            view
                        })
                    } else if let Some(build) = self
                        .handlers
                        .get()
                        .and_then(|h| h.context_menu.as_ref())
                        .cloned()
                    {
                        Some(build(Some(style)))
                    } else {
                        self.handlers
                            .get()
                            .and_then(|h| h.lazy_popover.as_ref())
                            .map(|lazy| (lazy.build)(Some(style)))
                    }
                })
            });
            let Some(view) = rebuilt else {
                return false;
            };
            if let Some(popover) = &mut self.popover {
                popover.root.update(view, &mut popover.gone);
                popover.styled_with = Some(Box::new(*style));
                self.sent.subtree_clean = false;
                self.sum();
                return true;
            }
            return false;
        }
        self.children
            .iter_mut()
            .any(|child| child.restyle_lazy_popover(anchor, style, text_actions))
    }

    /// Rebuilds an open tooltip at `anchor` in `style` when its backdrop
    /// polarity changes while visible.
    pub(crate) fn restyle_tooltip(&mut self, anchor: NodeId, style: &Style) -> bool
    where
        M: 'static,
    {
        if crate::input::id_of(self) == Some(anchor) {
            let Some(text) = self.handlers.tooltip() else {
                return false;
            };
            let Some(tooltip) = &mut self.tooltip else {
                return false;
            };
            let mut rebuilt = crate::controls::tooltip(text);
            rebuilt.in_style(style);
            tooltip.root.update(rebuilt, &mut tooltip.gone);
            tooltip.styled_with = Some(Box::new(*style));
            self.sent.subtree_clean = false;
            self.sum();
            return true;
        }
        self.children
            .iter_mut()
            .any(|child| child.restyle_tooltip(anchor, style))
    }

    pub(crate) fn open_context_menu(&mut self, menu: crate::input::ContextMenuOpen) -> bool {
        let opened = if crate::input::id_of(self) == Some(menu.id) {
            if let Some(make) = self
                .handlers
                .get()
                .and_then(|h| h.context_menu.as_ref())
                .cloned()
            {
                let view = if menu.touch.is_some() {
                    crate::density::with_inline_submenus(true, || make(None))
                } else {
                    make(None)
                };
                self.popover = Some(Popover::context_menu(
                    view, menu.local, menu.keyed, menu.touch, false,
                ));
                true
            } else {
                false
            }
        } else {
            self.children
                .iter_mut()
                .any(|child| child.open_context_menu(menu))
        };
        if opened {
            self.sent.subtree_clean = false;
            self.sum();
        }
        opened
    }

    pub(crate) fn open_text_context_menu(
        &mut self,
        menu: crate::input::ContextMenuOpen,
        actions: &Rc<std::cell::RefCell<Vec<(NodeId, crate::focus::TextAction)>>>,
        style: Option<&meridian_style::Style>,
    ) -> bool
    where
        M: Clone + 'static,
    {
        let Some(caps) = crate::focus::text_capabilities(self, menu.id) else {
            return false;
        };
        let mut built = crate::focus::build_text_context_menu(caps, menu.id, actions);
        if let Some(style) = style {
            built.in_style(style);
        }
        let mut view = Some(built);
        self.install_text_context_menu(menu, &mut view, style)
    }

    fn install_text_context_menu(
        &mut self,
        menu: crate::input::ContextMenuOpen,
        view: &mut Option<View<M>>,
        styled_with: Option<&Style>,
    ) -> bool {
        let opened = if crate::input::id_of(self) == Some(menu.id) {
            if let Some(built) = view.take() {
                self.popover = Some(
                    Popover::context_menu(built, menu.local, menu.keyed, menu.touch, true)
                        .with_style(styled_with),
                );
                true
            } else {
                false
            }
        } else {
            self.children
                .iter_mut()
                .any(|child| child.install_text_context_menu(menu, view, styled_with))
        };
        if opened {
            self.sent.subtree_clean = false;
            self.sum();
        }
        opened
    }

    pub(crate) fn has_submenu_popover(&self) -> bool {
        self.popover.as_ref().is_some_and(|p| p.options.submenu)
            || self
                .closed_popover
                .as_ref()
                .is_some_and(|p| p.options.submenu)
    }

    pub(crate) fn open_popover(&mut self, id: NodeId, keyed: bool) -> bool
    where
        M: Clone,
    {
        self.open_popover_within(id, false, keyed, false)
    }

    pub(crate) fn open_popover_for_touch(&mut self, id: NodeId) -> bool
    where
        M: Clone,
    {
        self.open_popover_within(id, false, false, true)
    }

    fn open_popover_within(&mut self, id: NodeId, within: bool, keyed: bool, touch: bool) -> bool
    where
        M: Clone,
    {
        let within = within || crate::input::id_of(self) == Some(id);
        if within {
            if let Some(mut popover) = self.closed_popover.take() {
                popover.root.arrived();
                popover.keyed = keyed;
                self.popover = Some(popover);
                self.sent.subtree_clean = false;
                self.sum();
                return true;
            }
            if self.popover.is_none()
                && let Some((side, build, dismissed)) = self
                    .handlers
                    .get()
                    .and_then(|h| h.lazy_popover.as_ref())
                    .map(|lazy| (lazy.side, Rc::clone(&lazy.build), lazy.dismissed.clone()))
            {
                let view = if touch {
                    crate::density::with_inline_submenus(true, || build(None))
                } else {
                    build(None)
                };
                self.popover = Some(Popover::lazy_owned(side, view, dismissed, keyed, touch));
                self.sent.subtree_clean = false;
                self.sum();
                return true;
            }
        }
        let mut opened = self
            .children
            .iter_mut()
            .any(|child| child.open_popover_within(id, within, keyed, touch));
        if !opened
            && let Some(popover) = &mut self.popover
            && popover.root.open_popover_within(id, false, keyed, touch)
        {
            opened = true;
        }
        if opened {
            self.sent.subtree_clean = false;
            self.sum();
        }
        opened
    }

    fn close_nested_popovers(&mut self, told: &mut Vec<M>)
    where
        M: Clone,
    {
        if self.popover.as_ref().is_some_and(|p| p.options.owned) {
            self.close_popover(told);
        }
        for child in &mut self.children {
            child.close_nested_popovers(told);
        }
    }

    fn close_popover(&mut self, told: &mut Vec<M>) -> bool
    where
        M: Clone,
    {
        let Some(mut popover) = self.popover.take_if(|popover| popover.options.owned) else {
            return false;
        };
        popover.root.close_nested_popovers(told);
        told.extend(popover.options.dismissed.clone());
        if !popover.lazy {
            popover.root.reset_owned_stacks();
            self.closed_popover = Some(popover);
        }
        self.sent.subtree_clean = false;
        self.sum();
        true
    }

    pub(crate) fn close_popover_at(&mut self, id: NodeId, told: &mut Vec<M>) -> bool
    where
        M: Clone,
    {
        if !self.holds.anchors {
            return false;
        }
        let closed = if self.sent.group.as_ref().is_some_and(|(own, _)| *own == id) {
            self.close_popover(told)
        } else {
            self.children
                .iter_mut()
                .any(|child| child.close_popover_at(id, told))
                || self
                    .popover
                    .as_mut()
                    .is_some_and(|popover| popover.root.close_popover_at(id, told))
        };
        if closed {
            self.sent.subtree_clean = false;
            self.sum();
        }
        closed
    }

    pub(crate) fn popover_open_within(&self) -> bool {
        self.popover
            .as_ref()
            .is_some_and(|popover| popover.options.owned)
            || self.children.iter().any(Self::popover_open_within)
    }

    pub(crate) fn popover_anchor_within(&self) -> Option<NodeId> {
        if self
            .popover
            .as_ref()
            .is_some_and(|popover| popover.options.owned)
        {
            return crate::input::id_of(self);
        }
        self.children.iter().find_map(Self::popover_anchor_within)
    }
}
