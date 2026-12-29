use super::click_point;
use super::keyed;
use super::take_popover;
use crate::WidgetLayout;
use crate::draw::drawn;
use crate::input::keyed_center;
use crate::tree::Node;
use crate::view::Key;

#[test]
fn search_entry_autofocus_is_opt_in_and_builder_supports_suffix_focus_and_submit() {
    use crate::Widget;
    let plain = super::super::search_entry("hi", "Find", |_| 0u8);
    let node = drawn(plain, 300.0, 60.0);
    let field = keyed(&node, Key::of("field")).expect("inner entry");
    assert!(
        !field.handlers.autofocus(),
        "plain search_entry must not autofocus by default"
    );

    let rich = super::super::search_entry("hi", "Find", |_| 0u8)
        .autofocus()
        .on_focus(u8::from)
        .on_submit(7)
        .suffix(crate::label("1/3").key("matches"));
    let mut node = drawn(rich, 300.0, 60.0);
    let field = keyed(&node, Key::of("field")).expect("inner entry");
    assert!(field.handlers.autofocus());
    assert!(field.handlers.get().is_some_and(|h| h.focus.is_some()));
    assert!(keyed(&node, Key::of("matches")).is_some());

    let mut focus = crate::focus::Focus::default();
    let mut typesetter = meridian_text::Typesetter::default();
    focus.keyboard(true);
    focus.mark(&mut node);
    let mut told = Vec::new();
    let enter = crate::Keystroke {
        keysym: crate::Keysym::Return,
        plain: crate::Keysym::Return,
        latin_keysym: Some(crate::Keysym::Return),
        keycode: 36,
        pressed: true,
        repeat: false,
        modifiers: crate::Modifiers::default(),
        text: String::new(),
    };
    focus.key(&mut node, &enter, &mut typesetter, &mut told);
    assert_eq!(told, [7]);

    let shown = super::super::search_entry("", "Find", |_| 0u8).focus_on_show();
    let node = drawn(shown, 300.0, 60.0);
    let field = keyed(&node, Key::of("field")).expect("inner entry");
    assert!(field.handlers.take_focus());

    let disabled = super::super::search_entry("hi", "Find", |_| 0u8).enabled(false);
    let node = drawn(disabled, 300.0, 60.0);
    let field = keyed(&node, Key::of("field")).expect("inner entry");
    assert!(node.handlers.insensitive());
    assert!(field.handlers.insensitive());
}

#[test]
fn search_bar_preserves_caller_margins_on_its_child() {
    use crate::{Insets, Widget, WidgetLayout};
    let child = super::super::search_entry("", "Find", |_| ())
        .margin(Insets {
            top: 40.0,
            ..Insets::default()
        })
        .key("inner");
    let bar = super::super::search_bar(true, child);
    let node = drawn(bar, 400.0, 120.0);
    let inner = keyed(&node, Key::of("inner")).expect("inner search entry");
    assert!(
        inner.place.y >= 40.0 - 0.5,
        "child top margin should be preserved inside search_bar, got y={}",
        inner.place.y
    );
}

#[test]
fn search_bar_matches_sections_content_width_and_responsive_margins() {
    use crate::{
        Widget,
        preferences::{NARROW_PAGE_SIDES, PAGE_MOST, PAGE_SIDES},
    };

    fn absolute_x<M>(node: &Node<M>, target: Key, acc: f32) -> Option<(f32, f32)> {
        let x = acc + node.place.x;
        if node.key == Some(target) {
            return Some((x, node.place.width));
        }
        node.children
            .iter()
            .find_map(|child| absolute_x(child, target, x))
    }

    let content_most = PAGE_MOST - 2.0 * PAGE_SIDES;
    for (window_w, expected_x, expected_w) in [
        (800.0, (800.0 - content_most) / 2.0, content_most),
        (650.0, PAGE_SIDES, 650.0 - 2.0 * PAGE_SIDES),
        (360.0, NARROW_PAGE_SIDES, 360.0 - 2.0 * NARROW_PAGE_SIDES),
    ] {
        let bar = super::super::search_bar(
            true,
            super::super::search_entry("", "Find", |_| ()).key("entry"),
        );
        let mut root = Node::new(bar);
        let mut typesetter = meridian_text::Typesetter::default();
        root.allocate_root(
            crate::tree::Place {
                x: 0.0,
                y: 0.0,
                width: window_w,
                height: 120.0,
            },
            &mut typesetter,
        );
        let (x, w) = absolute_x(&root, Key::of("entry"), 0.0).expect("entry");
        assert!(
            (x - expected_x).abs() < 0.5 && (w - expected_w).abs() < 0.5,
            "at width={window_w}: expected x={expected_x} w={expected_w}, got x={x} w={w}"
        );
    }
}

#[derive(Clone, Debug)]
enum SearchClearMsg {
    Grid,
    Search(String),
    Focus(bool),
    ResetFocusLog,
}

struct SearchClearApp {
    query: String,
    focus_events: Vec<bool>,
}

impl crate::surface::Component for SearchClearApp {
    type Message = SearchClearMsg;

    fn update(&mut self, msg: SearchClearMsg) {
        match msg {
            SearchClearMsg::Grid => {}
            SearchClearMsg::Search(text) => self.query = text,
            SearchClearMsg::Focus(on) => self.focus_events.push(on),
            SearchClearMsg::ResetFocusLog => self.focus_events.clear(),
        }
    }

    fn view(&self, _: &crate::Context) -> Vec<crate::surface::Surface<SearchClearMsg>> {
        use crate::{Widget, WidgetInput};
        let body = crate::column![
            crate::button("Grid")
                .on_press(SearchClearMsg::Grid)
                .autofocus()
                .key("grid"),
            super::super::search_entry(&self.query, "Find", SearchClearMsg::Search)
                .on_focus(SearchClearMsg::Focus)
                .key("search"),
        ]
        .spacing(8.0)
        .min_size(320.0, 120.0);
        vec![crate::surface::layer(
            "win",
            crate::surface::LayerOptions::default(),
            body,
        )]
    }
}

#[test]
fn search_entry_clear_keeps_focus_without_blur_and_survives_earlier_autofocus() {
    let mut driver = crate::testing::Driver::with_size(400.0, 200.0, |_| SearchClearApp {
        query: "report".to_owned(),
        focus_events: Vec::new(),
    });
    let field_pt = keyed_center(
        driver.primary_root(),
        crate::input::Frame::SURFACE,
        Key::of("field"),
    )
    .expect("search field center");
    driver.click_at(field_pt.0, field_pt.1);
    assert_eq!(driver.focused().as_deref(), Some("Find"));

    driver.send(SearchClearMsg::ResetFocusLog);
    let clear_pt = keyed_center(
        driver.primary_root(),
        crate::input::Frame::SURFACE,
        Key::of("clear"),
    )
    .expect("clear button center");
    driver.pointer_down(clear_pt.0, clear_pt.1);
    driver.pointer_up();
    assert_eq!(driver.with(|app| app.query.clone()), "");
    assert!(!driver.with(|app| app.focus_events.contains(&false)));
    assert_eq!(driver.focused().as_deref(), Some("Find"));

    driver.type_into("Find", "touch");
    driver.click_at(field_pt.0, field_pt.1);
    driver.send(SearchClearMsg::ResetFocusLog);
    let clear_pt = keyed_center(
        driver.primary_root(),
        crate::input::Frame::SURFACE,
        Key::of("clear"),
    )
    .expect("clear button center for touch");
    let t0 = std::time::Instant::now();
    driver.touch_down(1, clear_pt.0, clear_pt.1, t0);
    driver.touch_up(1, t0 + std::time::Duration::from_millis(20));
    assert_eq!(driver.with(|app| app.query.clone()), "");
    assert!(!driver.with(|app| app.focus_events.contains(&false)));
    assert_eq!(driver.focused().as_deref(), Some("Find"));

    driver.type_into("Find", "a11y");
    driver.press("Clear");
    assert_eq!(driver.with(|app| app.query.clone()), "");
}

#[test]
fn search_entry_disabled_omits_or_disables_clear_button() {
    let disabled = super::super::search_entry("hi", "Find", |_| 0u8).enabled(false);
    let node = drawn(disabled, 300.0, 60.0);
    assert!(
        keyed(&node, Key::of("clear")).is_none_or(|clear| clear.handlers.insensitive()),
        "disabled search_entry must not carry an enabled Clear button"
    );
}

type RectTuple = (f32, f32, f32, f32);

fn keyed_node_frame<M>(
    node: &Node<M>,
    parent: crate::input::Frame,
    target: Key,
) -> Option<(&Node<M>, crate::input::Frame)> {
    let frame = parent.of(node);
    if node.key == Some(target) {
        return Some((node, frame));
    }
    node.children
        .iter()
        .enumerate()
        .filter(|(_, child)| node.shown.shows(child))
        .find_map(|(idx, child)| keyed_node_frame(child, frame.within_child(node, idx), target))
}

fn node_rect<M>(node: &Node<M>, frame: crate::input::Frame) -> RectTuple {
    (
        frame.x,
        frame.y,
        node.place.width * frame.scale,
        node.place.height * frame.scale,
    )
}

fn search_child_rect<M>(root: &Node<M>, pill_key: &str, child_key: &str) -> Option<RectTuple> {
    let (pill, pill_frame) =
        keyed_node_frame(root, crate::input::Frame::SURFACE, Key::of(pill_key))
            .expect("search pill");
    pill.children
        .iter()
        .enumerate()
        .filter(|(_, child)| pill.shown.shows(child))
        .find_map(|(idx, child)| {
            keyed_node_frame(
                child,
                pill_frame.within_child(pill, idx),
                Key::of(child_key),
            )
        })
        .map(|(node, frame)| node_rect(node, frame))
}

fn search_pill_and_field_rects<M>(root: &Node<M>, pill_key: &str) -> (RectTuple, RectTuple) {
    let (pill, pill_frame) =
        keyed_node_frame(root, crate::input::Frame::SURFACE, Key::of(pill_key))
            .expect("search pill");
    let field = search_child_rect(root, pill_key, "field").expect("search field");
    (node_rect(pill, pill_frame), field)
}

struct SearchSlotApp {
    query: String,
}

impl crate::surface::Component for SearchSlotApp {
    type Message = String;

    fn update(&mut self, query: String) {
        self.query = query;
    }

    fn view(&self, _: &crate::Context) -> Vec<crate::surface::Surface<String>> {
        use crate::{Align, Widget};
        let body = crate::column![
            super::super::search_entry(&self.query, "Intrinsic", std::convert::identity)
                .align(Align::Start, Align::Start)
                .key("intrinsic"),
            super::super::search_entry(&self.query, "Expanded", std::convert::identity)
                .expand_width()
                .key("expanded"),
            super::super::search_entry(&self.query, "Suffix", std::convert::identity)
                .suffix(crate::label("1/3").key("matches"))
                .align(Align::Start, Align::Start)
                .key("with-suffix"),
            super::super::search_entry(&self.query, "Small", std::convert::identity)
                .small()
                .align(Align::Start, Align::Start)
                .key("small"),
            super::super::search_entry(&self.query, "Disabled", std::convert::identity)
                .enabled(false)
                .align(Align::Start, Align::Start)
                .key("disabled"),
        ]
        .spacing(8.0)
        .min_size(360.0, 260.0);
        vec![crate::surface::layer(
            "win",
            crate::surface::LayerOptions::default(),
            body,
        )]
    }
}

fn assert_typed_search_slot_layout<M>(
    root: &Node<M>,
    keys: &[&str],
    empty_rects: &[(RectTuple, RectTuple)],
    empty_suffix: RectTuple,
) {
    for (idx, &key) in keys.iter().enumerate() {
        let (pill, field) = search_pill_and_field_rects(root, key);
        assert_eq!(
            pill, empty_rects[idx].0,
            "{key}: typing first character must not shift outer pill rect"
        );
        if key == "disabled" {
            assert_eq!(
                field, empty_rects[idx].1,
                "disabled entry must not reserve clear button clearance"
            );
            continue;
        }
        let clear = search_child_rect(root, key, "clear").expect("clear button rect");
        assert!(
            empty_rects[idx].1.2 > field.2 + 16.0,
            "{key}: empty entry ({}) must be wider than non-empty entry ({}) with Clear",
            empty_rects[idx].1.2,
            field.2
        );
        let clear_gap = clear.0 - (field.0 + field.2);
        assert!(
            (clear_gap - 6.0).abs() < 0.5,
            "{key}: non-empty entry must reserve 6 px clearance before Clear, got {clear_gap}"
        );
        if key == "with-suffix" {
            let typed_suffix = search_child_rect(root, "with-suffix", "matches")
                .expect("matches suffix while typed");
            assert_eq!(
                typed_suffix, empty_suffix,
                "with-suffix: suffix must not shift when Clear appears"
            );
            assert!(
                clear.0 + clear.2 <= typed_suffix.0 - 5.5,
                "with-suffix: Clear must stay to the left of suffixes"
            );
        }
    }
}

#[test]
fn search_entry_keeps_pill_rect_fixed_and_reclaims_clear_space_when_empty() {
    let mut driver = crate::testing::Driver::with_size(400.0, 320.0, |_| SearchSlotApp {
        query: String::new(),
    });
    let keys = ["intrinsic", "expanded", "with-suffix", "small", "disabled"];
    let empty_rects: Vec<_> = keys
        .iter()
        .map(|key| search_pill_and_field_rects(driver.primary_root(), key))
        .collect();
    let empty_suffix =
        search_child_rect(driver.primary_root(), "with-suffix", "matches").expect("matches suffix");
    let dims = |(pill, field): (RectTuple, RectTuple)| {
        (pill.2, pill.3, field.0 - pill.0, field.2, field.3)
    };
    assert_eq!(
        dims(empty_rects[0]),
        dims(empty_rects[4]),
        "disabled search_entry must keep the same pill and empty field dimensions as enabled"
    );
    // Empty entry reclaims clear button width up to symmetric side padding
    // (or 6 px before suffixes) instead of reserving the 28 px Clear slot.
    for (key, expected_right_inset) in [
        ("intrinsic", super::super::SPIN_BUTTON_TEXT),
        ("expanded", super::super::SPIN_BUTTON_TEXT),
        ("small", 10.0),
        ("disabled", super::super::SPIN_BUTTON_TEXT),
    ] {
        let (pill, field) = search_pill_and_field_rects(driver.primary_root(), key);
        let right_inset = (pill.0 + pill.2) - (field.0 + field.2);
        assert!(
            (right_inset - expected_right_inset).abs() < 0.5,
            "{key}: empty entry must span to {expected_right_inset} px from pill end, got {right_inset}"
        );
    }
    let (_, suffix_empty_field) = search_pill_and_field_rects(driver.primary_root(), "with-suffix");
    let gap_to_suffix = empty_suffix.0 - (suffix_empty_field.0 + suffix_empty_field.2);
    assert!(
        (gap_to_suffix - 6.0).abs() < 0.5,
        "with-suffix: empty entry must span up to 6 px before suffix, got gap {gap_to_suffix}"
    );

    driver.type_into("Intrinsic", "a");
    assert_eq!(driver.with(|app| app.query.clone()), "a");
    assert_typed_search_slot_layout(driver.primary_root(), &keys, &empty_rects, empty_suffix);
    let disabled_pill = keyed(driver.primary_root(), Key::of("disabled")).expect("disabled");
    assert!(
        keyed(disabled_pill, Key::of("clear")).is_none(),
        "disabled search_entry must omit clear button"
    );

    let clear_rect =
        search_child_rect(driver.primary_root(), "intrinsic", "clear").expect("clear rect");
    driver.click_at(
        clear_rect.0 + clear_rect.2 / 2.0,
        clear_rect.1 + clear_rect.3 / 2.0,
    );
    assert_eq!(driver.with(|app| app.query.clone()), "");
    for (idx, key) in keys.iter().enumerate() {
        assert_eq!(
            search_pill_and_field_rects(driver.primary_root(), key),
            empty_rects[idx],
            "{key}: clicking clear must keep pill rect fixed and restore full empty entry width"
        );
    }
}

fn assert_clear_enter_edits(
    edits: &[meridian_canvas::Edit],
    clear_id: meridian_canvas::NodeId,
    expected_curve: meridian_canvas::Curve,
    reduced: bool,
) {
    use meridian_canvas::{Channel, Edit};

    let initial_scale = edits.iter().find_map(|edit| match edit {
        Edit::Node { id, node } if *id == clear_id => node.channel(Channel::Scale),
        _ => None,
    });
    let enter_opacity = edits.iter().any(|edit| {
        matches!(
            edit,
            Edit::Animate(anim)
                if anim.node == clear_id
                    && anim.channel == Channel::Opacity
                    && (anim.target[0] - 1.0).abs() < 1e-4
                    && anim.curve == expected_curve
        )
    });
    let enter_scale = edits.iter().any(|edit| {
        matches!(
            edit,
            Edit::Animate(anim)
                if anim.node == clear_id
                    && anim.channel == Channel::Scale
                    && (anim.target[0] - 1.0).abs() < 1e-4
                    && anim.curve == expected_curve
        )
    });
    assert!(
        enter_opacity,
        "reduced={reduced}: clear must fade in on Spring::QUICK"
    );
    if reduced {
        assert!(
            !enter_scale,
            "reduced motion must not animate scale on clear enter"
        );
        assert!(
            initial_scale.is_none_or(|s| (s[0] - 1.0).abs() < 1e-4),
            "reduced motion must start clear at scale 1.0, got {initial_scale:?}"
        );
    } else {
        assert!(
            initial_scale.is_some_and(|s| s[0] < 1.0 && (s[0] - 0.75).abs() < 1e-4),
            "normal motion must start clear scaled down to 0.75, got {initial_scale:?}"
        );
        assert!(
            enter_scale,
            "normal motion must animate clear scale to 1.0 on Spring::QUICK"
        );
    }
}

fn assert_clear_exit_edits(
    edits: &[meridian_canvas::Edit],
    clear_id: meridian_canvas::NodeId,
    expected_curve: meridian_canvas::Curve,
    reduced: bool,
) {
    use meridian_canvas::{Channel, Edit};

    let exit_opacity = edits.iter().any(|edit| {
        matches!(
            edit,
            Edit::Animate(anim)
                if anim.node == clear_id
                    && anim.channel == Channel::Opacity
                    && anim.target[0].abs() < 1e-4
                    && anim.cookie != 0
                    && anim.curve == expected_curve
        )
    });
    let exit_scale = edits.iter().find_map(|edit| match edit {
        Edit::Animate(anim)
            if anim.node == clear_id
                && anim.channel == Channel::Scale
                && anim.curve == expected_curve =>
        {
            Some(anim.target[0])
        }
        _ => None,
    });
    assert!(
        exit_opacity,
        "reduced={reduced}: clear must fade out on Spring::QUICK"
    );
    if reduced {
        assert!(
            exit_scale.is_none(),
            "reduced motion must not animate scale on clear exit, got {exit_scale:?}"
        );
    } else {
        assert!(
            exit_scale.is_some_and(|s| s < 1.0 && (s - 0.75).abs() < 1e-4),
            "normal motion must shrink clear to 0.75 on exit, got {exit_scale:?}"
        );
    }
}

#[test]
fn search_entry_clear_animates_with_scaled_fade_and_degrades_under_reduced_motion() {
    use crate::draw::{DrawMode, Ids, Pace, drawn_with_mode};
    use meridian_canvas::Curve;
    use meridian_motion::Spring;
    use meridian_style::{Choices, Style};

    let style = Style::new(Choices::default());
    let expected_curve = Curve::Spring {
        response: Spring::QUICK.response as f32,
    };
    let place = crate::tree::Place {
        x: 0.0,
        y: 0.0,
        width: 300.0,
        height: 60.0,
    };
    let view = |text: &str| {
        crate::View::from(super::super::search_entry(text, "Find", |_| ())).styled_in(&style)
    };

    for reduced in [false, true] {
        let mode = DrawMode {
            pace: Pace {
                speed: 1.0,
                reduced,
                ..Pace::default()
            },
            ..DrawMode::default()
        };
        let mut typesetter = meridian_text::Typesetter::default();
        let mut ids = Ids::default();
        let mut root = Node::new(view(""));
        root.allocate_root(place, &mut typesetter);
        drawn_with_mode(
            &mut root,
            &mut typesetter,
            &mut ids,
            &mut Vec::new(),
            mode,
            false,
        );

        let mut gone = Vec::new();
        root.update(view("a"), &mut gone);
        root.allocate_root(place, &mut typesetter);
        let mut enter_edits = Vec::new();
        drawn_with_mode(
            &mut root,
            &mut typesetter,
            &mut ids,
            &mut enter_edits,
            mode,
            false,
        );
        let clear_id = keyed(&root, Key::of("clear"))
            .and_then(|node| node.sent.group.as_ref())
            .map(|(id, _)| *id)
            .expect("mounted clear group");
        assert_clear_enter_edits(&enter_edits, clear_id, expected_curve, reduced);

        root.update(view(""), &mut gone);
        root.allocate_root(place, &mut typesetter);
        let mut exit_edits = Vec::new();
        drawn_with_mode(
            &mut root,
            &mut typesetter,
            &mut ids,
            &mut exit_edits,
            mode,
            false,
        );
        assert_clear_exit_edits(&exit_edits, clear_id, expected_curve, reduced);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ComboClearMsg {
    Search(String),
    Pick(usize),
}

struct ComboClearApp {
    search: String,
    chosen: Option<usize>,
}

impl crate::surface::Component for ComboClearApp {
    type Message = ComboClearMsg;

    fn update(&mut self, msg: ComboClearMsg) {
        match msg {
            ComboClearMsg::Search(text) => self.search = text,
            ComboClearMsg::Pick(at) => self.chosen = Some(at),
        }
    }

    fn view(&self, _: &crate::Context) -> Vec<crate::surface::Surface<ComboClearMsg>> {
        let row = super::super::search_combo_row(
            "City",
            &[
                super::super::Choice::new("Kyiv"),
                super::super::Choice::new("Lviv"),
            ],
            self.chosen,
            &self.search,
            ComboClearMsg::Search,
            ComboClearMsg::Pick,
        );
        vec![crate::surface::layer(
            "win",
            crate::surface::LayerOptions::default(),
            crate::card_list([row]).min_size(400.0, 0.0),
        )]
    }
}

#[test]
fn search_combo_row_clear_keeps_popover_open_and_field_focused() {
    let combo: crate::View<ComboClearMsg> = super::super::search_combo_row(
        "City",
        &[
            super::super::Choice::new("Kyiv"),
            super::super::Choice::new("Lviv"),
        ],
        Some(0),
        "ky",
        ComboClearMsg::Search,
        ComboClearMsg::Pick,
    )
    .into();
    let popup = take_popover(combo).expect("search combo popover");
    let mut root = drawn(popup, 320.0, 300.0);
    let field_id = keyed(&root, Key::of("field"))
        .and_then(crate::input::id_of)
        .expect("combo search field id");
    let clear_pt = keyed_center(&root, crate::input::Frame::SURFACE, Key::of("clear"))
        .expect("combo clear button center");
    let mut focus = crate::focus::Focus::default();
    let mut fingers = crate::input::Fingers::default();
    let mut typesetter = meridian_text::Typesetter::default();
    focus.keyboard(true);
    focus.mark(&mut root);
    assert_eq!(focus.focused(), Some(field_id));

    let mut told = Vec::new();
    click_point(
        &mut root,
        &mut focus,
        &mut fingers,
        &mut typesetter,
        clear_pt,
        &mut told,
    );
    assert_eq!(told, vec![ComboClearMsg::Search(String::new())]);
    assert!(!fingers.pressed.picked);
    assert_eq!(focus.focused(), Some(field_id));

    let mut driver = crate::testing::Driver::new(|_| ComboClearApp {
        search: String::new(),
        chosen: Some(0),
    });
    driver.press("City");
    driver.type_into("Search", "ky");
    assert!(driver.shows("Kyiv"));
    assert!(!driver.shows("Lviv"));
    driver.press("Clear");
    assert_eq!(driver.with(|app| app.search.clone()), "");
    assert!(driver.shows("Lviv"));
}
