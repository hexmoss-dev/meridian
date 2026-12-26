use std::{any::Any, rc::Rc};

use meridian_style::{Scheme, Style};

use super::{Axis, Kind, Paint, Trace, View, empty};

pub(crate) type MadeInStyle<M> = Box<dyn FnOnce(&Style) -> View<M>>;

pub(crate) trait Making<M> {
    fn same(&self, kept: &dyn Any) -> bool;

    fn make(self: Box<Self>) -> (View<M>, Box<dyn Any>);
}

pub(super) struct Kept<D, M> {
    pub(super) of: D,
    pub(super) build: fn(&D) -> View<M>,
}

impl<D: PartialEq + 'static, M: 'static> Making<M> for Kept<D, M> {
    fn same(&self, kept: &dyn Any) -> bool {
        kept.downcast_ref::<Self>()
            .is_some_and(|kept| std::ptr::fn_addr_eq(kept.build, self.build) && kept.of == self.of)
    }

    fn make(self: Box<Self>) -> (View<M>, Box<dyn Any>) {
        ((self.build)(&self.of), self)
    }
}

struct KeptWith<M, P> {
    making: Box<dyn Making<M>>,
    param: P,
    apply: fn(View<M>, &P) -> View<M>,
}

struct KeptWithState<M, P> {
    inner: Box<dyn Any>,
    param: P,
    apply: fn(View<M>, &P) -> View<M>,
}

impl<M: 'static, P: PartialEq + 'static> Making<M> for KeptWith<M, P> {
    fn same(&self, kept: &dyn Any) -> bool {
        kept.downcast_ref::<KeptWithState<M, P>>()
            .is_some_and(|kept| {
                std::ptr::fn_addr_eq(kept.apply, self.apply)
                    && kept.param == self.param
                    && self.making.same(&*kept.inner)
            })
    }

    fn make(self: Box<Self>) -> (View<M>, Box<dyn Any>) {
        let Self {
            making,
            param,
            apply,
        } = *self;
        let (made, inner) = making.make();
        let transformed = apply(made, &param);
        (
            transformed,
            Box::new(KeptWithState {
                inner,
                param,
                apply,
            }),
        )
    }
}

struct InStyle<M> {
    making: Box<dyn Making<M>>,
    style: Style,
    under_glass_header: bool,
}

struct KeptInStyle {
    inner: Box<dyn Any>,
    style: Style,
    under_glass_header: bool,
}

impl<M: 'static> Making<M> for InStyle<M> {
    fn same(&self, kept: &dyn Any) -> bool {
        kept.downcast_ref::<KeptInStyle>().is_some_and(|kept| {
            kept.style == self.style
                && kept.under_glass_header == self.under_glass_header
                && self.making.same(&*kept.inner)
        })
    }

    fn make(self: Box<Self>) -> (View<M>, Box<dyn Any>) {
        let Self {
            making,
            style,
            under_glass_header,
        } = *self;
        let (mut made, inner) = crate::density::with_style(&style, || making.make());
        made.in_style_with(&style, under_glass_header, false);
        (
            made,
            Box::new(KeptInStyle {
                inner,
                style,
                under_glass_header,
            }),
        )
    }
}

impl<M: 'static> View<M> {
    #[cfg(test)]
    pub(crate) fn styled_in(mut self, style: &Style) -> Self {
        self.in_style(style);
        self
    }

    pub(crate) fn in_style(&mut self, style: &Style) {
        self.in_style_with(style, false, false);
    }

    pub(crate) fn in_style_defer_popovers(&mut self, style: &Style) {
        self.in_style_with(style, false, true);
    }

    fn in_style_with(&mut self, style: &Style, under_glass_header: bool, defer_popovers: bool) {
        let scoped_style;
        let style = if self.look.scheme_glass_polarity {
            scoped_style = style.for_glass_polarity(matches!(style.scheme, Scheme::Light));
            &scoped_style
        } else {
            style
        };
        let under_glass_header = under_glass_header
            || (!matches!(self.kind, Kind::Scroll(_))
                && self.handlers.get().is_some_and(|h| {
                    h.scrolled_past_top.is_some()
                        || h.run
                            .as_deref()
                            .is_some_and(|r| r.scrolled_past_top.is_some())
                }));
        if let Kind::Styled(_) = self.kind
            && let Kind::Styled(make) = std::mem::replace(&mut self.kind, Kind::Empty)
        {
            self.kind = Kind::Overlay(vec![crate::density::with_style(style, || make(style))]);
        }
        for styling in std::mem::take(&mut self.styling) {
            styling(&mut self.layout, self.look.get_or_insert(), style);
        }
        if let Some(look) = self.look.get_mut() {
            look.in_style(style);
        }
        if let Some(alternate) = &mut self.alternate {
            for styling in std::mem::take(&mut alternate.styling) {
                styling(&mut alternate.layout, &mut alternate.look, style);
            }
            alternate.look.in_style(style);
        }
        self.in_style_kind(style, under_glass_header, defer_popovers);
        self.in_style_handlers(style, defer_popovers);
    }

    fn in_style_kind(&mut self, style: &Style, under_glass_header: bool, defer_popovers: bool) {
        let style = *style;
        if let Some(children) = self.kind.children_mut() {
            for child in children {
                child.in_style_with(&style, under_glass_header, defer_popovers);
            }
            return;
        }
        let paint = |paint: &mut Option<Paint>| *paint = paint.map(|paint| paint.in_style(&style));
        match &mut self.kind {
            Kind::Scroll(scroll) => {
                if under_glass_header && scroll.axis == Axis::Down {
                    scroll.glass_header = true;
                }
                scroll.bar_ends.resolve(&style);
                scroll.clip_top = !(scroll.full_bleed_top
                    || (scroll.glass_header
                        && crate::view::widget::material::app_glass_active(&style)));
                scroll
                    .content
                    .in_style_with(&style, under_glass_header, defer_popovers);
                if let Some(pinned) = &mut scroll.pinned {
                    pinned.in_style_with(&style, false, defer_popovers);
                }
            }
            Kind::Marquee(content, _) => {
                content.in_style_with(&style, under_glass_header, defer_popovers);
            }
            Kind::LazyGrid(grid) => {
                let build = Rc::clone(&grid.build);
                grid.build = Rc::new(move |at| {
                    let mut cell = crate::density::with_style(&style, || build(at));
                    cell.in_style(&style);
                    cell
                });
            }
            Kind::LazyList(list) => {
                let build = Rc::clone(&list.build);
                list.build = Rc::new(move |at| {
                    let mut row = crate::density::with_style(&style, || build(at));
                    row.in_style(&style);
                    row
                });
            }
            Kind::Kept(making) => {
                let unstyled = std::mem::replace(
                    making,
                    Box::new(Kept {
                        of: (),
                        build: |()| empty(),
                    }),
                );
                *making = Box::new(InStyle {
                    making: unstyled,
                    style,
                    under_glass_header,
                });
            }
            Kind::Label(label) => {
                paint(&mut label.color);
                for span in &mut label.spans {
                    paint(&mut span.color);
                }
            }
            Kind::Icon(icon) => paint(&mut icon.color),
            Kind::Entry(entry) => {
                paint(&mut entry.color);
                for span in &mut entry.spans {
                    paint(&mut span.color);
                }
            }
            Kind::Path(path) => {
                path.trace = match path.trace {
                    Trace::Fill(fill) => Trace::Fill(fill.in_style(&style)),
                    Trace::Line(width, line) => Trace::Line(width, line.in_style(&style)),
                };
            }
            Kind::Levels(spec) => spec.in_style(&style),
            Kind::CodeEditor(spec) => spec.in_style(&style),
            Kind::RichText(spec) => spec.in_style(&style),
            Kind::Picture(_) | Kind::Spinner | Kind::Empty => {}
            Kind::Boxed(_)
            | Kind::Overlay(_)
            | Kind::SidePanel(_)
            | Kind::Centred(_)
            | Kind::Form(_, _)
            | Kind::Grid(_)
            | Kind::Columns(_)
            | Kind::Wrap(_)
            | Kind::Stack(_) => unreachable!("container children handled above"),
            Kind::Styled(_) => unreachable!("a view made in the style is made first"),
        }
    }

    fn in_style_handlers(&mut self, style: &Style, defer_popovers: bool) {
        let style = *style;
        if !defer_popovers
            && let Some(popover) = &mut self.popover
            && !popover.styled
        {
            popover.root.in_style(&style);
            popover.styled = true;
        }
        if let Some(carries) = self.handlers.get_mut().and_then(|h| h.carries.as_mut()) {
            let icon = Rc::clone(&carries.icon);
            carries.icon = Rc::new(move |lifting| {
                let mut made = crate::density::with_style(&style, || icon(lifting));
                made.in_style(&style);
                made
            });
        }
        if let Some(menu) = self
            .handlers
            .get_mut()
            .and_then(|h| h.context_menu.as_mut())
        {
            let build = Rc::clone(menu);
            *menu = Rc::new(move |override_style| {
                let mut view = build(None);
                view.in_style(override_style.unwrap_or(&style));
                view
            });
        }
        if let Some(lazy) = self
            .handlers
            .get_mut()
            .and_then(|h| h.lazy_popover.as_mut())
        {
            let build = Rc::clone(&lazy.build);
            lazy.build = Rc::new(move |override_style| {
                let mut view = build(None);
                view.in_style(override_style.unwrap_or(&style));
                view
            });
        }
    }

    pub(crate) fn wrap_kept<P: PartialEq + 'static>(
        &mut self,
        param: P,
        apply: fn(Self, &P) -> Self,
    ) -> bool {
        let Kind::Kept(making) = &mut self.kind else {
            return false;
        };
        let inner = std::mem::replace(
            making,
            Box::new(Kept {
                of: (),
                build: |()| empty(),
            }),
        );
        *making = Box::new(KeptWith {
            making: inner,
            param,
            apply,
        });
        true
    }

    pub(crate) fn wrap_styled<P: 'static>(
        &mut self,
        param: P,
        apply: fn(Self, &P) -> Self,
    ) -> bool {
        let Kind::Styled(make) = &mut self.kind else {
            return false;
        };
        let inner = std::mem::replace(make, Box::new(|_| empty()));
        *make = Box::new(move |style| apply(inner(style), &param));
        true
    }
}
