use std::{any::Any, cell::Cell, rc::Rc};

use meridian_canvas::Contrast;
use meridian_style::{Scheme, Style};

use super::{Axis, GlassScope, Kind, Look, Paint, Scroll, Trace, View, empty};

thread_local! {
    static GLASS_SCOPE: Cell<Option<GlassScope>> = const { Cell::new(None) };
}

pub(crate) fn active_glass_scope() -> Option<GlassScope> {
    GLASS_SCOPE.get()
}

fn with_glass_scope<R>(scope: Option<GlassScope>, f: impl FnOnce() -> R) -> R {
    struct Reset(Option<GlassScope>);
    impl Drop for Reset {
        fn drop(&mut self) {
            GLASS_SCOPE.set(self.0);
        }
    }
    let _reset = Reset(GLASS_SCOPE.replace(scope));
    f()
}

const fn root_glass_scope(style: &Style) -> Option<GlassScope> {
    if style.glass {
        Some(GlassScope::Adaptive)
    } else {
        None
    }
}

const fn resolve_glass_scope(
    requested: Option<GlassScope>,
    inherited: Option<GlassScope>,
) -> Option<GlassScope> {
    match requested {
        Some(scope) => Some(scope),
        None => inherited,
    }
}

fn scoped_style_for<'a>(
    surface_style: &'a Style,
    scope: Option<GlassScope>,
    storage: &'a mut Option<Style>,
) -> &'a Style {
    match scope {
        None | Some(GlassScope::Adaptive) => surface_style,
        Some(GlassScope::Scheme) => storage.insert(
            surface_style.for_glass_polarity(matches!(surface_style.scheme, Scheme::Light)),
        ),
        Some(GlassScope::Light) => storage.insert(surface_style.for_glass_polarity(true)),
        Some(GlassScope::Dark) => storage.insert(surface_style.for_glass_polarity(false)),
    }
}

fn lock_crystal_contrast(look: &mut Look, scope: Option<GlassScope>) {
    let target = match scope {
        Some(GlassScope::Dark) => Contrast::Dark,
        Some(GlassScope::Light) => Contrast::Light,
        None | Some(GlassScope::Scheme | GlassScope::Adaptive) => return,
    };
    if let Some(glass) = &mut look.glass
        && glass.contrast.is_adaptive()
    {
        glass.contrast = target;
    }
    if let Some(lens) = &mut look.held_lens
        && lens.glass.contrast.is_adaptive()
    {
        lens.glass.contrast = target;
    }
}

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
    glass_scope: Option<GlassScope>,
    under_glass_header: bool,
}

struct KeptInStyle {
    inner: Box<dyn Any>,
    style: Style,
    glass_scope: Option<GlassScope>,
    under_glass_header: bool,
}

impl<M: 'static> Making<M> for InStyle<M> {
    fn same(&self, kept: &dyn Any) -> bool {
        kept.downcast_ref::<KeptInStyle>().is_some_and(|kept| {
            kept.style == self.style
                && kept.glass_scope == self.glass_scope
                && kept.under_glass_header == self.under_glass_header
                && self.making.same(&*kept.inner)
        })
    }

    fn make(self: Box<Self>) -> (View<M>, Box<dyn Any>) {
        let Self {
            making,
            style,
            glass_scope,
            under_glass_header,
        } = *self;
        let (mut made, inner) = crate::density::with_style(&style, || making.make());
        let mut scoped_storage = None;
        let current_style = scoped_style_for(&style, glass_scope, &mut scoped_storage);
        made.in_style_with(StyleContext {
            surface_style: &style,
            style: current_style,
            scope: glass_scope,
            under_glass_header,
            defer_popovers: false,
        });
        (
            made,
            Box::new(KeptInStyle {
                inner,
                style,
                glass_scope,
                under_glass_header,
            }),
        )
    }
}

#[derive(Clone, Copy)]
struct StyleContext<'a> {
    surface_style: &'a Style,
    style: &'a Style,
    scope: Option<GlassScope>,
    under_glass_header: bool,
    defer_popovers: bool,
}

fn in_style_scroll<M: 'static>(scroll: &mut Scroll<M>, ctx: StyleContext<'_>) {
    if ctx.under_glass_header && scroll.axis == Axis::Down {
        scroll.glass_header = true;
    }
    scroll.bar_ends.resolve(ctx.style);
    scroll.clip_top = !(scroll.full_bleed_top
        || (scroll.glass_header && crate::view::widget::material::app_glass_active(ctx.style)));
    scroll.content.in_style_with(ctx);
    if let Some(pinned) = &mut scroll.pinned {
        pinned.in_style_with(StyleContext {
            under_glass_header: false,
            ..ctx
        });
    }
}

impl<M: 'static> View<M> {
    #[cfg(test)]
    pub(crate) fn styled_in(mut self, style: &Style) -> Self {
        self.in_style(style);
        self
    }

    pub(crate) fn in_style(&mut self, style: &Style) {
        self.in_style_with(StyleContext {
            surface_style: style,
            style,
            scope: root_glass_scope(style),
            under_glass_header: false,
            defer_popovers: false,
        });
    }

    pub(crate) fn in_style_defer_popovers(&mut self, style: &Style) {
        self.in_style_with(StyleContext {
            surface_style: style,
            style,
            scope: root_glass_scope(style),
            under_glass_header: false,
            defer_popovers: true,
        });
    }

    fn in_style_with(&mut self, ctx: StyleContext<'_>) {
        let scope = resolve_glass_scope(self.look.glass_scope, ctx.scope);
        let mut scoped_storage = None;
        let style = if scope == ctx.scope {
            ctx.style
        } else {
            scoped_style_for(ctx.surface_style, scope, &mut scoped_storage)
        };
        let under_glass_header = ctx.under_glass_header
            || (!matches!(self.kind, Kind::Scroll(_))
                && self.handlers.get().is_some_and(|h| {
                    h.scrolled_past_top.is_some()
                        || h.run
                            .as_deref()
                            .is_some_and(|r| r.scrolled_past_top.is_some())
                }));
        with_glass_scope(scope, || {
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
                lock_crystal_contrast(look, scope);
            }
        });
        let child_ctx = StyleContext {
            surface_style: ctx.surface_style,
            style,
            scope,
            under_glass_header,
            defer_popovers: ctx.defer_popovers,
        };
        self.apply_alternate_style(child_ctx);
        self.in_style_kind(child_ctx);
        self.in_style_handlers(ctx.surface_style, ctx.defer_popovers);
    }

    fn apply_alternate_style(&mut self, ctx: StyleContext<'_>) {
        let Some(alternate) = &mut self.alternate else {
            return;
        };
        let alt_scope = resolve_glass_scope(alternate.look.glass_scope, ctx.scope);
        let mut alt_storage = None;
        let alt_style = if alt_scope == ctx.scope {
            ctx.style
        } else {
            scoped_style_for(ctx.surface_style, alt_scope, &mut alt_storage)
        };
        with_glass_scope(alt_scope, || {
            for styling in std::mem::take(&mut alternate.styling) {
                styling(&mut alternate.layout, &mut alternate.look, alt_style);
            }
            alternate.look.in_style(alt_style);
            lock_crystal_contrast(&mut alternate.look, alt_scope);
        });
    }

    fn in_style_kind(&mut self, ctx: StyleContext<'_>) {
        if let Some(children) = self.kind.children_mut() {
            for child in children {
                child.in_style_with(ctx);
            }
            return;
        }
        if self.in_style_deferred_kind(ctx) || self.in_style_text_and_path(ctx.style) {
            return;
        }
        self.in_style_widget_leaf(ctx.style);
    }

    fn in_style_deferred_kind(&mut self, ctx: StyleContext<'_>) -> bool {
        match &mut self.kind {
            Kind::Scroll(scroll) => in_style_scroll(scroll, ctx),
            Kind::Marquee(content, _) => {
                content.in_style_with(ctx);
            }
            Kind::LazyGrid(grid) => {
                let build = Rc::clone(&grid.build);
                let style = *ctx.style;
                let surface_style = *ctx.surface_style;
                let scope = ctx.scope;
                grid.build = Rc::new(move |at| {
                    let mut cell = crate::density::with_style(&style, || build(at));
                    cell.in_style_with(StyleContext {
                        surface_style: &surface_style,
                        style: &style,
                        scope,
                        under_glass_header: false,
                        defer_popovers: false,
                    });
                    cell
                });
            }
            Kind::LazyList(list) => {
                let build = Rc::clone(&list.build);
                let style = *ctx.style;
                let surface_style = *ctx.surface_style;
                let scope = ctx.scope;
                list.build = Rc::new(move |at| {
                    let mut row = crate::density::with_style(&style, || build(at));
                    row.in_style_with(StyleContext {
                        surface_style: &surface_style,
                        style: &style,
                        scope,
                        under_glass_header: false,
                        defer_popovers: false,
                    });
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
                    style: *ctx.surface_style,
                    glass_scope: ctx.scope,
                    under_glass_header: ctx.under_glass_header,
                });
            }
            _ => return false,
        }
        true
    }

    fn in_style_text_and_path(&mut self, style: &Style) -> bool {
        let paint = |paint: &mut Option<Paint>| *paint = paint.map(|paint| paint.in_style(style));
        match &mut self.kind {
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
                    Trace::Fill(fill) => Trace::Fill(fill.in_style(style)),
                    Trace::Line(width, line) => Trace::Line(width, line.in_style(style)),
                };
            }
            _ => return false,
        }
        true
    }

    fn in_style_widget_leaf(&mut self, style: &Style) {
        match &mut self.kind {
            Kind::Levels(spec) => spec.in_style(style),
            Kind::CodeEditor(spec) => spec.in_style(style),
            Kind::RichText(spec) => spec.in_style(style),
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
            Kind::Scroll(_)
            | Kind::Marquee(_, _)
            | Kind::LazyGrid(_)
            | Kind::LazyList(_)
            | Kind::Kept(_)
            | Kind::Label(_)
            | Kind::Icon(_)
            | Kind::Entry(_)
            | Kind::Path(_) => unreachable!("handled above"),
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
