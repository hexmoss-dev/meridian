use super::{RecordingShowing, ViewDrawHarness, find_group_id_by_key, has_channel_animation};

fn build_resize_motion_root(
    win: &crate::app_window::AppWindow,
    push: &std::rc::Rc<dyn Fn(crate::app_window::AppWindowMessage)>,
    style: &meridian_style::Style,
    extra_banner: bool,
) -> crate::View<()> {
    use crate::{
        Body, Page, Widget, WidgetLayout, card_list, column, level_bar, paint,
        preferences::{sidebar as pref_sidebar, sidebar_item, sidebar_title},
        progress, section, slider,
        surface::WindowOptions,
        switch_row,
        view::Key,
        view_switcher, views,
    };

    let sidebar = pref_sidebar([(
        sidebar_title("General").key("sec-general"),
        vec![
            sidebar_item("video-display-symbolic", "Display", true, ()).key("display"),
            sidebar_item("audio-volume-high-symbolic", "Sound", false, ()).key("sound"),
        ],
    )]);
    let card = card_list(views![
        switch_row("Night Light", true, ()).subtitle("Shift display colors"),
        slider(0.5, |_, _| ()).expand_width(),
        progress(paint::ACCENT, 0.6),
        level_bar(0.4, 1.0),
    ]);
    let banner = extra_banner.then(|| crate::banner("Pending notice").key("departing-banner"));
    let page = Page::scrolled(column![..banner, section("Display").content(card)].spacing(12.0))
        .title("Settings")
        .middle(view_switcher(["General", "Advanced", "About"], 0, |_| ()));
    let mut root_view = win
        .managed_window(
            Key::of("main"),
            WindowOptions::default(),
            Body::sidebar(sidebar, page),
            std::rc::Rc::clone(push),
            std::rc::Rc::new(|| {}),
            1.0,
        )
        .into_root();
    root_view.in_style(style);
    root_view
}

struct ResizeDrawHarness {
    drawn: crate::app::Drawn,
    root: crate::tree::Node<()>,
    gone: Vec<crate::tree::Node<()>>,
    showing: RecordingShowing,
    display: crate::display::Display,
    typesetter: meridian_text::Typesetter,
    style: meridian_style::Style,
}

impl ResizeDrawHarness {
    fn new(
        display: crate::display::Display,
        win: &crate::app_window::AppWindow,
        push: &std::rc::Rc<dyn Fn(crate::app_window::AppWindowMessage)>,
    ) -> Self {
        let showing = RecordingShowing::new(&display);
        let style = meridian_style::Style::new(meridian_style::Choices::default());
        let root = crate::tree::Node::new(build_resize_motion_root(win, push, &style, true));
        Self {
            drawn: crate::app::Drawn::default(),
            root,
            gone: Vec::new(),
            showing,
            display,
            typesetter: meridian_text::Typesetter::default(),
            style,
        }
    }

    fn update_and_draw(
        &mut self,
        win: &crate::app_window::AppWindow,
        push: &std::rc::Rc<dyn Fn(crate::app_window::AppWindowMessage)>,
        extra_banner: bool,
        size: (u32, u32),
    ) -> Vec<meridian_canvas::Edit> {
        let view = build_resize_motion_root(win, push, &self.style, extra_banner);
        self.root.update(view, &mut self.gone);
        self.showing.edits.borrow_mut().clear();
        let on = crate::app::On {
            surface: &self.showing,
            parent: None,
            size,
            content: crate::tree::Place {
                x: 0.0,
                y: 0.0,
                width: size.0 as f32,
                height: size.1 as f32,
            },
            solid: None,
            shows: true,
            track_arrivals: false,
            snap_layout: false,
            snap_on_resize: true,
            snap_glass_ink: false,
        };
        let _ = self.drawn.draw(
            on,
            &mut self.root,
            &mut self.gone,
            None,
            &self.display,
            &mut self.typesetter,
            &self.style,
        );
        std::mem::take(&mut *self.showing.edits.borrow_mut())
    }
}

#[test]
fn drawn_draw_snaps_layout_and_cancels_departing_on_surface_resize_while_preserving_fixed_size_motion()
 {
    use std::{cell::RefCell, rc::Rc};

    use meridian_canvas::{Channel, Edit};

    use crate::{
        About,
        app_window::{AppWindow, AppWindowMessage},
        display::Display,
        focus::touch_tests::spawn_loupe_stub_server,
    };

    let _loop = meridian_loop::Loop::new().expect("loop");
    let (client, _, server) = spawn_loupe_stub_server(meridian_canvas::WIRE_PROTOCOL_VERSION);
    let display = Display::from_socket(client).expect("display");
    let queue: Rc<RefCell<Vec<AppWindowMessage>>> = Rc::new(RefCell::new(Vec::new()));
    let push: Rc<dyn Fn(AppWindowMessage)> = {
        let q = Rc::clone(&queue);
        Rc::new(move |msg: AppWindowMessage| q.borrow_mut().push(msg))
    };
    let mut win = AppWindow::on_run(None, About::default(), &push);
    let mut harness = ResizeDrawHarness::new(display, &win, &push);

    win.update_changed(AppWindowMessage::Sized(900.0, 640.0));
    let _ = harness.update_and_draw(&win, &push, true, (900, 640));

    // Same-breakpoint resizes cancel departing views and emit zero Translation/Bounds animations.
    for (idx, &(w, h)) in [(740, 620), (820, 630), (920, 660)].iter().enumerate() {
        win.update_changed(AppWindowMessage::Sized(w as f32, h as f32));
        let edits = harness.update_and_draw(&win, &push, idx == 1, (w, h));
        let layout_anims: Vec<_> = edits
            .iter()
            .filter(|e| {
                matches!(
                    e,
                    Edit::Animate(a)
                        if matches!(a.channel, Channel::Translation | Channel::Bounds)
                )
            })
            .collect();
        assert!(
            layout_anims.is_empty(),
            "same-breakpoint resize to {w}x{h} must emit zero Translation/Bounds animations, got {layout_anims:?}"
        );
    }

    win.update_changed(AppWindowMessage::Sidebar);
    let toggle_edits = harness.update_and_draw(&win, &push, false, (920, 660));
    assert!(
        toggle_edits
            .iter()
            .any(|e| matches!(e, Edit::Animate(a) if a.channel == Channel::Translation)),
        "non-resize sidebar toggle must animate Translation"
    );

    win.update_changed(AppWindowMessage::Sidebar);
    let post_resize_toggle = harness.update_and_draw(&win, &push, false, (920, 660));
    assert!(
        post_resize_toggle
            .iter()
            .any(|e| matches!(e, Edit::Animate(a) if a.channel == Channel::Translation)),
        "fixed-size sidebar toggle after resize must still animate"
    );

    drop(harness);
    server.join().expect("server thread");
}

#[test]
fn sidebar_breakpoint_resize_animates_slide_while_same_breakpoint_resize_snaps() {
    use std::{cell::RefCell, rc::Rc};

    use meridian_canvas::{Channel, Edit};

    use crate::{
        About,
        app_window::{AppWindow, AppWindowMessage},
        display::Display,
        focus::touch_tests::spawn_loupe_stub_server,
        view::Key,
    };

    let _loop = meridian_loop::Loop::new().expect("loop");
    let (client, _, server) = spawn_loupe_stub_server(meridian_canvas::WIRE_PROTOCOL_VERSION);
    let display = Display::from_socket(client).expect("display");
    let queue: Rc<RefCell<Vec<AppWindowMessage>>> = Rc::new(RefCell::new(Vec::new()));
    let push: Rc<dyn Fn(AppWindowMessage)> = {
        let q = Rc::clone(&queue);
        Rc::new(move |msg: AppWindowMessage| q.borrow_mut().push(msg))
    };
    let mut win = AppWindow::on_run(None, About::default(), &push);
    let mut harness = ResizeDrawHarness::new(display, &win, &push);

    win.update_changed(AppWindowMessage::Sized(900.0, 640.0));
    let _ = harness.update_and_draw(&win, &push, true, (900, 640));

    // Same-breakpoint resize stays snapped with zero Translation/Bounds animations.
    win.update_changed(AppWindowMessage::Sized(740.0, 620.0));
    let same_edits = harness.update_and_draw(&win, &push, false, (740, 620));
    let same_layout_anims: Vec<_> = same_edits
        .iter()
        .filter(|e| {
            matches!(
                e,
                Edit::Animate(a)
                    if matches!(a.channel, Channel::Translation | Channel::Bounds)
            )
        })
        .collect();
    assert!(
        same_layout_anims.is_empty(),
        "same-breakpoint resize must snap without Translation/Bounds animations: {same_layout_anims:?}"
    );

    let sidebar_id =
        find_group_id_by_key(&harness.root, Key::of("sidebar")).expect("sidebar group id");

    // Crossing wide -> narrow animates sidebar Translation (to -width) and Opacity (to 0).
    win.update_changed(AppWindowMessage::Sized(520.0, 580.0));
    let hide_edits = harness.update_and_draw(&win, &push, false, (520, 580));
    assert!(
        hide_edits.iter().any(|e| matches!(
            e,
            Edit::Animate(a)
                if a.node == sidebar_id
                    && a.channel == Channel::Translation
                    && a.target[0] < -100.0
        )),
        "wide -> narrow resize must animate sidebar Translation off-screen: {hide_edits:?}"
    );
    assert!(
        hide_edits.iter().any(|e| matches!(
            e,
            Edit::Animate(a)
                if a.node == sidebar_id
                    && a.channel == Channel::Opacity
                    && a.target[0].abs() < 1e-4
        )),
        "wide -> narrow resize must animate sidebar Opacity to 0: {hide_edits:?}"
    );

    // Crossing narrow -> wide animates sidebar Translation back to 0 and Opacity back to 1.
    win.update_changed(AppWindowMessage::Sized(660.0, 600.0));
    let show_edits = harness.update_and_draw(&win, &push, false, (660, 600));
    assert!(
        show_edits.iter().any(|e| matches!(
            e,
            Edit::Animate(a)
                if a.node == sidebar_id
                    && a.channel == Channel::Translation
                    && a.target[0].abs() < 1e-4
        )),
        "narrow -> wide resize must animate sidebar Translation back to 0: {show_edits:?}"
    );
    assert!(
        show_edits.iter().any(|e| matches!(
            e,
            Edit::Animate(a)
                if a.node == sidebar_id
                    && a.channel == Channel::Opacity
                    && (a.target[0] - 1.0).abs() < 1e-4
        )),
        "narrow -> wide resize must animate sidebar Opacity back to 1: {show_edits:?}"
    );

    drop(harness);
    server.join().expect("server thread");
}

#[test]
fn lazy_grid_column_reflow_animates_on_resize_while_same_column_resize_snaps() {
    use meridian_canvas::Channel;
    use meridian_style::{Choices, Style};

    use crate::{Widget, WidgetLayout, empty, lazy_grid, scroll, view::Axis};

    let _loop = meridian_loop::Loop::new().expect("loop");
    let style = Style::new(Choices::default());
    let make = || -> crate::View<()> {
        scroll(
            Axis::Down,
            lazy_grid(4, 12, (140.0, 90.0), |index| {
                empty().min_size(140.0, 90.0).key(index)
            })
            .fit_columns(1, 6)
            .spacing(12.0),
        )
        .expand()
        .into()
    };

    let mut harness = ViewDrawHarness::new(make(), &style);
    let _ = harness.draw_at(None, (640, 480), &style);

    // 1px..20px resize keeping 4 columns must snap without layout animations.
    let same_cols = harness.draw_at(Some(make()), (620, 480), &style);
    assert!(
        !has_channel_animation(&same_cols, Channel::Translation)
            && !has_channel_animation(&same_cols, Channel::Bounds),
        "same-column LazyGrid resize must snap: {same_cols:?}"
    );

    // Crossing from 4 -> 3 columns must smoothly animate kept cells' positions.
    let reflow = harness.draw_at(Some(make()), (440, 480), &style);
    assert!(
        has_channel_animation(&reflow, Channel::Translation),
        "column-count change on LazyGrid resize must animate Translation: {reflow:?}"
    );

    harness.finish();
}

#[test]
fn form_row_trailing_to_stacked_reflow_animates_on_resize_while_steady_resize_snaps() {
    use meridian_canvas::Channel;
    use meridian_style::{Choices, Style};

    use crate::{WidgetLayout, list_row, section, sections, slider};

    let _loop = meridian_loop::Loop::new().expect("loop");
    let style = Style::new(Choices::default());
    let make = || -> crate::View<()> {
        sections([section("Glass").rows([list_row("App Glass Clarity")
            .subtitle("Controls how frosted floating app surfaces appear over content")
            .in_form()
            .suffix(slider(0.25, |_, _| ()))])])
        .expand()
        .into()
    };

    let mut harness = ViewDrawHarness::new(make(), &style);
    let _ = harness.draw_at(None, (640, 400), &style);

    // Steady resize keeping Trailing layout must snap.
    let steady = harness.draw_at(Some(make()), (620, 400), &style);
    assert!(
        !has_channel_animation(&steady, Channel::Translation)
            && !has_channel_animation(&steady, Channel::Bounds),
        "steady Fitted::Form resize within Trailing must snap: {steady:?}"
    );

    // Crossing into Stacked layout must animate the reflow.
    let stacked = harness.draw_at(Some(make()), (340, 400), &style);
    assert!(
        has_channel_animation(&stacked, Channel::Translation)
            || has_channel_animation(&stacked, Channel::Bounds),
        "Trailing -> Stacked Fitted::Form resize must animate reflow: {stacked:?}"
    );

    harness.finish();
}

#[test]
fn transition_on_resize_allows_entering_and_leaving_fade_while_plain_resize_snaps() {
    use meridian_canvas::{Channel, Edit};
    use meridian_motion::Spring;
    use meridian_style::{Choices, Style};

    use crate::{Widget, WidgetLayout, WidgetMotion, column, empty, label, view::Key};

    let _loop = meridian_loop::Loop::new().expect("loop");
    let style = Style::new(Choices::default());
    let make = |show_opt_in: bool, show_plain: bool| -> crate::View<()> {
        let opted = column![
            ..show_opt_in.then(|| label("Filter bar")
                .min_size(120.0, 32.0)
                .fade_transition(Spring::QUICK)
                .key("opt-in-banner")),
            empty().min_size(120.0, 40.0).key("opt-in-body"),
        ]
        .transition_on_resize(Spring::QUICK, show_opt_in)
        .key("opt-in-box");
        let plain = column![
            ..show_plain.then(|| label("Plain bar")
                .min_size(120.0, 32.0)
                .fade_transition(Spring::QUICK)
                .key("plain-banner")),
            empty().min_size(120.0, 40.0).key("plain-body"),
        ]
        .key("plain-box");
        column![opted, plain].spacing(8.0).expand().into()
    };

    let mut harness = ViewDrawHarness::new(make(false, true), &style);
    let _ = harness.draw_at(None, (600, 300), &style);

    // Same key on resize snaps with zero animations.
    let same = harness.draw_at(Some(make(false, true)), (590, 300), &style);
    assert!(
        !has_channel_animation(&same, Channel::Translation)
            && !has_channel_animation(&same, Channel::Opacity),
        "unchanged transition_on_resize key on resize must snap: {same:?}"
    );

    // Key flip on resize fades in the opted-in banner and slides its sibling,
    // while the plain sibling drops its banner immediately without fading out.
    let plain_banner_id =
        find_group_id_by_key(&harness.root, Key::of("plain-banner")).expect("plain banner id");
    let enter = harness.draw_at(Some(make(true, false)), (520, 300), &style);
    let opt_in_banner_id =
        find_group_id_by_key(&harness.root, Key::of("opt-in-banner")).expect("opt-in banner id");
    assert!(
        enter.iter().any(|edit| matches!(
            edit,
            Edit::Animate(anim)
                if anim.node == opt_in_banner_id
                    && anim.channel == Channel::Opacity
                    && (anim.target[0] - 1.0).abs() < 1e-4
        )),
        "entering child inside active transition_on_resize must fade in: {enter:?}"
    );
    assert!(
        has_channel_animation(&enter, Channel::Translation),
        "sibling inside active transition_on_resize must glide Translation: {enter:?}"
    );
    assert!(
        !enter.iter().any(|edit| matches!(
            edit,
            Edit::Animate(anim)
                if anim.node == plain_banner_id && anim.channel == Channel::Opacity
        )),
        "leaving child outside transition_on_resize must cancel immediately: {enter:?}"
    );

    // Key flip back on resize fades out the opted-in banner cleanly.
    let leave = harness.draw_at(Some(make(false, false)), (600, 300), &style);
    assert!(
        leave.iter().any(|edit| matches!(
            edit,
            Edit::Animate(anim)
                if anim.node == opt_in_banner_id
                    && anim.channel == Channel::Opacity
                    && anim.target[0].abs() < 1e-4
        )),
        "leaving child inside active transition_on_resize must fade out to 0: {leave:?}"
    );

    harness.finish();
}

fn build_corner_morph_view(
    win: &crate::app_window::AppWindow,
    noop: &std::rc::Rc<dyn Fn(crate::app_window::AppWindowMessage)>,
    style: &meridian_style::Style,
) -> crate::View<()> {
    use meridian_canvas::Point;
    use meridian_style::Tier;

    use crate::{
        Body, Page, Widget, WidgetLayout, WidgetLook, column, empty,
        surface::WindowOptions,
        view::{BoxShadow, Key, WidgetMaterial},
    };

    let content = column![
        crate::overlay![crate::label("Card")]
            .min_size(120.0, 40.0)
            .background(style.card.background)
            .box_shadow(BoxShadow {
                offset: Point { x: 0.0, y: 2.0 },
                blur: 8.0,
                spread: 0.0,
                color: [0.0, 0.0, 0.0, 0.25],
                inset: false,
            })
            .radius(12.0)
            .clip()
            .key("rounded-card"),
        empty()
            .min_size(120.0, 40.0)
            .tier_glass(Tier::Card)
            .radius(12.0)
            .key("positive-glass"),
        empty()
            .min_size(120.0, 40.0)
            .tier_glass(Tier::Card)
            .radii([
                12.0 * style.corner_scale,
                -12.0,
                12.0 * style.corner_scale,
                12.0 * style.corner_scale,
            ])
            .key("flare-glass"),
    ]
    .spacing(8.0);
    win.managed_window(
        Key::of("corners-main"),
        WindowOptions::default(),
        Body::page(Page::new(content).title("Corners")),
        std::rc::Rc::clone(noop),
        std::rc::Rc::new(|| {}),
        style.corner_scale,
    )
    .into_root()
}

#[test]
fn corner_scale_change_emits_radii_animations_for_rounded_nodes_and_glides_inset() {
    use std::rc::Rc;

    use meridian_canvas::{Channel, Edit, NodeData};
    use meridian_style::{Choices, Style};

    use crate::{
        About,
        app_window::{AppWindow, AppWindowMessage},
    };

    let _loop = meridian_loop::Loop::new().expect("loop");
    let base_choices = Choices {
        glass: true,
        app: true,
        glass_apps: true,
        ..Choices::default()
    };
    let default_style = Style::new(Choices {
        corner_scale: 1.0,
        ..base_choices
    });
    let large_style = Style::new(Choices {
        corner_scale: 1.5,
        ..base_choices
    });
    let noop: Rc<dyn Fn(AppWindowMessage)> = Rc::new(|_| {});
    let mut win = AppWindow::on_run(None, About::default(), &noop);
    win.update_changed(AppWindowMessage::Sized(640.0, 480.0));

    let mut harness = ViewDrawHarness::new(
        build_corner_morph_view(&win, &noop, &default_style),
        &default_style,
    );
    let initial = harness.draw_at(None, (640, 480), &default_style);

    let kind_by_id: std::collections::HashMap<_, _> = initial
        .iter()
        .filter_map(|edit| match edit {
            Edit::Node { id, node } => Some((
                *id,
                match node {
                    NodeData::Group(_) => "group",
                    NodeData::Rectangle(_) => "rect",
                    NodeData::Shadow(_) => "shadow",
                    NodeData::Glass(_) => "glass",
                    _ => "other",
                },
            )),
            _ => None,
        })
        .collect();

    let morph = harness.draw_at(
        Some(build_corner_morph_view(&win, &noop, &large_style)),
        (640, 480),
        &large_style,
    );
    let radii_anims: Vec<_> = morph
        .iter()
        .filter_map(|edit| match edit {
            Edit::Animate(anim) if anim.channel == Channel::Radii => Some(anim),
            _ => None,
        })
        .collect();
    assert!(
        !radii_anims.is_empty(),
        "corner_scale change must emit Channel::Radii animations"
    );
    assert!(
        radii_anims
            .iter()
            .all(|anim| anim.target.iter().all(|&v| v >= 0.0)),
        "Channel::Radii must skip negative glass flare radii: {radii_anims:?}"
    );
    let animated_kinds: std::collections::HashSet<&str> = radii_anims
        .iter()
        .filter_map(|anim| kind_by_id.get(&anim.node).copied())
        .collect();
    for expected in ["group", "rect", "shadow", "glass"] {
        assert!(
            animated_kinds.contains(expected),
            "expected Channel::Radii animation on {expected} node, got {animated_kinds:?}"
        );
    }
    assert!(
        has_channel_animation(&morph, Channel::Translation)
            || has_channel_animation(&morph, Channel::Bounds),
        "corner_scale change must glide window_inset layout shifts: {morph:?}"
    );

    harness.finish();
}
