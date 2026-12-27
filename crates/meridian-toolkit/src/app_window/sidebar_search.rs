use std::rc::Rc;

use meridian_motion::Spring;
use meridian_style::Tier;

use crate::{
    WidgetAccess, WidgetInput, WidgetLayout, WidgetLook, WidgetMotion, controls, navigation,
    view::{Align, Axis, Insets, View, Widget, empty},
};

use super::chrome::Chrome;

const SIDEBAR_SEARCH_SCROLL_KEY: &str = "\0sidebar-search";
// Top alpha of the soft scroll fade behind the sidebar search pill with app
// glass enabled: stays translucent so the gradient remains a backdrop-band
// slice coalescing with the search pill while hiding text slivers above it.
const SIDEBAR_SEARCH_FADE_GLASS_ALPHA: f32 = 0.94;

impl<M: Clone + 'static> Chrome<'_, M> {
    #[track_caller]
    pub(super) fn compose_sidebar_search(
        &self,
        mut content: View<M>,
        search: View<M>,
        top_inset: f32,
        on_sidebar: bool,
        has_top: bool,
    ) -> View<M> {
        let side_inset = self.window.inset().max(crate::preferences::SIDEBAR_SIDES);
        let fade_height = top_inset + navigation::capsule_height();
        let clearance = fade_height + super::TOOLBAR_SPACING;
        self.window.note_toolbar_key(SIDEBAR_SEARCH_SCROLL_KEY);
        content = apply_sidebar_search_clearance(content, clearance);
        let body = self.told.attach_scrolled_past_top(
            crate::overlay![content.expand()]
                .expand()
                .key("sidebar-search-body")
                .into(),
            SIDEBAR_SEARCH_SCROLL_KEY.to_owned(),
        );
        let fade = self
            .window
            .page_scrolled(SIDEBAR_SEARCH_SCROLL_KEY)
            .then(|| sidebar_search_fade(top_inset, fade_height, on_sidebar, has_top));
        let pill = sidebar_search_pill(search)
            .align(Align::Fill, Align::Start)
            .margin(Insets {
                top: top_inset,
                right: side_inset,
                bottom: 0.0,
                left: side_inset,
            });
        crate::overlay![body, ..fade, pill]
            .expand()
            .key("sidebar-search-area")
            .into()
    }
}

pub(super) fn sidebar_search_clear<M>(view: &View<M>) -> Option<crate::view::Edited<M>> {
    if let crate::view::Kind::Entry(field) = &view.kind {
        return (!field.text.as_str().is_empty())
            .then(|| view.handlers.get()?.input.as_ref().map(Rc::clone))
            .flatten();
    }
    if let Some(children) = view.kind.children() {
        return children.iter().find_map(sidebar_search_clear);
    }
    match &view.kind {
        crate::view::Kind::Scroll(scroll) => sidebar_search_clear(&scroll.content),
        crate::view::Kind::Marquee(child, _) => sidebar_search_clear(child),
        _ => None,
    }
}

fn strip_search_surface<M>(view: &mut View<M>) {
    if let Some(look) = view.look.get_mut() {
        controls::strip_glass_surface(look);
    }
    view.styling
        .push(Box::new(|_, look, _| controls::strip_glass_surface(look)));
    view.layout.least[1] = 0.0;
}

#[track_caller]
fn sidebar_search_pill<M>(mut search: View<M>) -> View<M> {
    let room = if matches!(search.kind, crate::view::Kind::Entry(_)) {
        Insets::x(super::TITLE_SIDES)
    } else {
        Insets::default()
    };
    strip_search_surface(&mut search);
    navigation::pill(
        search.expand_width().align(Align::Fill, Align::Center),
        room,
    )
    .expand_width()
    .focus_within()
    .input_region()
    .key("sidebar-search")
}

fn apply_sidebar_search_clearance<M: 'static>(mut view: View<M>, clearance: f32) -> View<M> {
    if prepare_sidebar_search_scroll(&mut view, clearance) {
        view
    } else {
        super::chrome::add_vertical_margin(view, clearance, 0.0)
    }
}

fn prepare_sidebar_search_scroll<M: 'static>(view: &mut View<M>, clearance: f32) -> bool {
    if view.wrap_kept(clearance.to_bits(), |made, &bits| {
        apply_sidebar_search_clearance(made, f32::from_bits(bits))
    }) || view.wrap_styled(clearance, |made, &pad| {
        apply_sidebar_search_clearance(made, pad)
    }) {
        return true;
    }
    match &mut view.kind {
        crate::view::Kind::Scroll(scroll) if scroll.axis == Axis::Down => {
            scroll.covered = scroll.covered.max(clearance);
            scroll.full_bleed_top = true;
            scroll.bar_ends.start = scroll.bar_ends.start.max(clearance);
            scroll.bar_ends.start_corner = crate::view::CornerClearance::None;
            scroll.content.layout.margin.top += clearance;
            if let Some(alt) = &mut scroll.content.alternate {
                alt.layout.margin.top += clearance;
            }
            true
        }
        crate::view::Kind::Overlay(children) => {
            let mut found = false;
            for child in children {
                found |= prepare_sidebar_search_scroll(child, clearance);
            }
            found
        }
        crate::view::Kind::Boxed(boxed) if boxed.axis == Axis::Down => boxed
            .children
            .first_mut()
            .is_some_and(|first| prepare_sidebar_search_scroll(first, clearance)),
        _ => false,
    }
}

#[track_caller]
fn glass_sidebar_search_fade<M: 'static>(
    style: &meridian_style::Style,
    ground: meridian_style::Color,
    cap_height: f32,
    fade_height: f32,
    on_sidebar: bool,
    has_top: bool,
) -> View<M> {
    let frost = crate::view::widget::material::surface_glass(style, Tier::Bar).frost;
    let bottom = meridian_style::alpha(ground, 0.0);
    let grad_height = (fade_height - cap_height).max(0.0);
    if has_top && cap_height > 0.0 {
        let top = meridian_style::alpha(ground, SIDEBAR_SEARCH_FADE_GLASS_ALPHA);
        let cap = empty()
            .min_size(0.0, cap_height)
            .align(Align::Fill, Align::Start)
            .background(ground)
            .key("sidebar-search-fade-cap");
        let grad = empty()
            .min_size(0.0, grad_height)
            .align(Align::Fill, Align::Start)
            .glass(
                crate::view::Glass::frosted(frost, meridian_canvas::Contrast::None)
                    .fade(grad_height)
                    .at_edge([true; 4]),
            )
            .background(crate::view::Fill::Gradient { top, bottom })
            .key("sidebar-search-fade-grad");
        return crate::column![cap, grad]
            .min_size(0.0, fade_height)
            .align(Align::Fill, Align::Start)
            .input_region()
            .hidden_from_access()
            .key("sidebar-search-fade")
            .into();
    }
    let top_alpha = if on_sidebar && style.app_glass() {
        SIDEBAR_SEARCH_FADE_GLASS_ALPHA.min(style.app_sidebar_glass().fill[3])
    } else {
        SIDEBAR_SEARCH_FADE_GLASS_ALPHA
    };
    let top = meridian_style::alpha(ground, top_alpha);
    empty()
        .min_size(0.0, fade_height)
        .align(Align::Fill, Align::Start)
        .glass(
            crate::view::Glass::frosted(frost, meridian_canvas::Contrast::None)
                .fade(fade_height)
                .at_edge([true; 4]),
        )
        .background(crate::view::Fill::Gradient { top, bottom })
        .input_region()
        .hidden_from_access()
        .key("sidebar-search-fade")
}

#[track_caller]
fn sidebar_search_fade<M: 'static>(
    top_inset: f32,
    fade_height: f32,
    on_sidebar: bool,
    has_top: bool,
) -> View<M> {
    let cap_height = top_inset.max(0.0);
    let grad_height = (fade_height - cap_height).max(0.0);
    crate::view::with_style(move |style| -> View<M> {
        let ground = if on_sidebar {
            style.sidebar.background
        } else {
            style.dialog.background
        };
        if crate::view::widget::material::app_glass_active(style) {
            return glass_sidebar_search_fade(
                style,
                ground,
                cap_height,
                fade_height,
                on_sidebar,
                has_top,
            );
        }
        let bottom = meridian_style::alpha(ground, 0.0);
        let cap = (cap_height > 0.0).then(|| {
            empty()
                .min_size(0.0, cap_height)
                .align(Align::Fill, Align::Start)
                .background(ground)
        });
        let grad = empty()
            .min_size(0.0, grad_height)
            .align(Align::Fill, Align::Start)
            .background(crate::view::Fill::Gradient {
                top: ground,
                bottom,
            });
        crate::column![..cap, grad]
            .min_size(0.0, fade_height)
            .align(Align::Fill, Align::Start)
            .input_region()
            .hidden_from_access()
            .key("sidebar-search-fade")
            .into()
    })
    .min_size(0.0, fade_height)
    .align(Align::Fill, Align::Start)
    .fade_transition(Spring::QUICK)
    .hidden_from_access()
    .key("sidebar-search-fade-wrap")
}
