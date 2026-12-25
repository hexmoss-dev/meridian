use super::super::CAPSULE;
use super::super::Crumb;
use super::super::path_bar;
use super::super::path_bar_with;
use crate::Context;
use crate::DropPhase;
use crate::surface::Component;
use crate::surface::LayerOptions;
use crate::surface::Surface;
use crate::surface::layer;
use crate::testing::Driver;
use crate::tree::Node;
use crate::view::Axis;
use crate::view::WidgetInput;
use meridian_style::Choices;
use meridian_style::Style;
use meridian_text::Typesetter;

#[derive(Default)]
struct Dropping {
    dropped: Vec<usize>,
}

impl Component for Dropping {
    type Message = Option<usize>;

    fn update(&mut self, dropped: Option<usize>) {
        self.dropped.extend(dropped);
    }

    fn view(&self, _: &Context) -> Vec<Surface<Option<usize>>> {
        let crumbs: Vec<Crumb<Option<usize>>> = ["Home", "Documents", "Notes"]
            .into_iter()
            .map(|name| Crumb {
                icon: None,
                name: name.to_owned(),
                open: None,
            })
            .collect();
        let bar = path_bar_with(
            crumbs,
            |_, _, _| None,
            |at, step| {
                step.on_drop(move |dropping| match dropping.phase {
                    DropPhase::Over => Some(None),
                    DropPhase::Dropped(_) => Some(Some(at)),
                    DropPhase::Left => None,
                })
            },
        );
        vec![layer("path", LayerOptions::default(), bar)]
    }
}

#[test]
fn files_dropped_on_a_step_are_told_with_its_index() {
    let mut driver = Driver::new(|_| Dropping::default());
    driver.drop_files("Documents", &["file:///tmp/a"]);
    driver.drop_files("Notes", &["file:///tmp/a"]);
    assert_eq!(driver.with(|dropping| dropping.dropped.clone()), [1, 2]);
}

#[test]
fn a_path_shrinks_below_its_crumbs_down_to_a_circle() {
    let crumb = |name: &str| Crumb {
        icon: None,
        name: name.to_owned(),
        open: (),
    };
    let mut typesetter = Typesetter::default();
    let mut node = Node::new(path_bar(vec![crumb("Home"), crumb("Documents")]));
    let (least, natural) = node.measure(Axis::Across, None, &mut typesetter);
    assert!(natural > 100.0, "{natural}");
    assert!((CAPSULE..natural).contains(&least), "{least}");
}

#[test]
fn a_path_without_room_folds_its_middle_keeping_its_first_step_and_last_two() {
    fn shown_keys(node: &Node<()>, keys: &mut Vec<crate::view::Key>) {
        for child in node.children.iter().filter(|child| node.shown.shows(child)) {
            keys.extend(child.key);
            shown_keys(child, keys);
        }
    }
    let folded_at = |width: f32| {
        let crumbs: Vec<_> = ["Home", "Projects", "Spiral", "Source", "Views", "Grid"]
            .into_iter()
            .map(|name| Crumb {
                icon: None,
                name: name.to_owned(),
                open: (),
            })
            .collect();
        let mut node = Node::new(path_bar(crumbs));
        node.allocate(
            crate::tree::Place {
                x: 0.0,
                y: 0.0,
                width,
                height: 40.0,
            },
            &mut Typesetter::default(),
        );
        let mut keys = Vec::new();
        shown_keys(&node, &mut keys);
        let has = |key: crate::view::Key| keys.contains(&key);
        (
            has(crate::view::Key::of("folded")),
            has(crate::view::Key::of(2_usize)),
            has(crate::view::Key::of(4_usize)),
        )
    };
    assert_eq!(folded_at(2000.0), (false, true, true), "whole with room");
    assert_eq!(folded_at(330.0), (true, false, true), "Spiral folded away");
}

#[test]
fn a_path_shorter_of_room_still_cuts_its_long_names_in_their_middle() {
    const LAST: &str = "Its last folder, whose name runs on at great length";
    fn shown_texts(node: &Node<()>, texts: &mut Vec<String>) {
        if let crate::tree::Shown::Label(text) = &node.shown {
            texts.push(text.label.text.clone());
        }
        for child in node.children.iter().filter(|child| node.shown.shows(child)) {
            shown_texts(child, texts);
        }
    }
    let shown_at = |width: f32| {
        let crumbs: Vec<_> = ["Home", "A folder whose name goes on", LAST]
            .into_iter()
            .map(|name| Crumb {
                icon: None,
                name: name.to_owned(),
                open: (),
            })
            .collect();
        let mut node = Node::new(path_bar(crumbs));
        node.allocate(
            crate::tree::Place {
                x: 0.0,
                y: 0.0,
                width,
                height: 40.0,
            },
            &mut Typesetter::default(),
        );
        let mut texts = Vec::new();
        shown_texts(&node, &mut texts);
        texts
    };
    assert_eq!(
        shown_at(2000.0),
        ["Home", "A folder whose name goes on", LAST]
    );
    assert_eq!(
        shown_at(420.0),
        ["Home", "A f… on", "Its last folde… great length"]
    );
    assert_eq!(shown_at(200.0), ["Its last folde… great length"]);
}

#[test]
fn path_bar_tab_bar_and_view_switcher_scale_and_stay_concentric_across_density_tiers() {
    use crate::{WidgetLayout, view::Align};

    let divisor = meridian_style::CONTINUOUS;
    for tier in meridian_style::Density::ALL {
        let expected = tier.metrics();
        let style = Style::new(Choices {
            density: tier,
            ..Choices::default()
        });
        crate::density::with_density(tier, || {
            let bar_view = super::super::path_bar(vec![
                Crumb {
                    icon: None,
                    name: "Home".to_owned(),
                    open: (),
                },
                Crumb {
                    icon: None,
                    name: "Docs".to_owned(),
                    open: (),
                },
            ])
            .align(Align::Start, Align::Start)
            .styled_in(&style);
            let bar_node = crate::draw::drawn(bar_view, 300.0, 60.0);
            assert!(
                (bar_node.place.height - expected.capsule_height).abs() < 0.01,
                "{tier:?} path_bar height must equal capsule_height ({}), got {}",
                expected.capsule_height,
                bar_node.place.height
            );
            let bar_outer = bar_node
                .look
                .drawn_radii(bar_node.place.width, bar_node.place.height)[0];
            let step = &bar_node.children[0].children[0].children[0];
            let step_inner = step.look.drawn_radii(step.place.width, step.place.height)[0];
            assert!(
                ((bar_outer - step_inner) - super::super::CAPSULE_ROOM / divisor).abs() < 1e-4,
                "{tier:?} path_bar: outer={bar_outer} inner={step_inner}"
            );

            let tab_view = crate::View::from(
                crate::tabs::tab_bar(["One"], 0, |_| (), |_| ()).align(Align::Start, Align::Start),
            )
            .styled_in(&style);
            let tab_node = crate::draw::drawn(tab_view, 300.0, 60.0);
            let tab_pill = &tab_node.children[0].children[0].children[0].children[0];
            assert!(
                (tab_pill.place.height - expected.capsule_height).abs() < 0.01,
                "{tier:?} tab_bar pill height must equal capsule_height ({}), got {}",
                expected.capsule_height,
                tab_pill.place.height
            );
            let tab_outer = tab_pill
                .look
                .drawn_radii(tab_pill.place.width, tab_pill.place.height)[0];
            let tab_face = &tab_pill.children[0];
            let tab_inner = tab_face
                .look
                .drawn_radii(tab_face.place.width, tab_face.place.height)[0];
            assert!(
                ((tab_outer - tab_inner) - super::super::CAPSULE_ROOM / divisor).abs() < 1e-4,
                "{tier:?} tab_bar: outer={tab_outer} inner={tab_inner}"
            );

            let switcher = crate::draw::drawn(
                super::super::view_switcher(["One", "Two"], 0, |i| i)
                    .align(Align::Start, Align::Start)
                    .styled_in(&style),
                300.0,
                60.0,
            );
            assert!(
                (switcher.place.height - expected.capsule_height).abs() < 0.01,
                "{tier:?} view_switcher height {} must equal capsule_height ({})",
                switcher.place.height,
                expected.capsule_height
            );
            let switcher_outer = switcher
                .look
                .drawn_radii(switcher.place.width, switcher.place.height)[0];
            let tab_btn = &switcher.children[0].children[0];
            let tab_btn_inner = tab_btn
                .look
                .drawn_radii(tab_btn.place.width, tab_btn.place.height)[0];
            assert!(
                ((switcher_outer - tab_btn_inner) - super::super::CAPSULE_ROOM / divisor).abs()
                    < 1e-4,
                "{tier:?} view_switcher: outer={switcher_outer} inner={tab_btn_inner}"
            );
        });
    }
}

#[test]
fn path_bar_last_crumb_does_not_nest_app_glass_inside_pill() {
    use meridian_canvas::{Edit, NodeData};

    let app_glass = Style::new(Choices {
        app: true,
        glass: true,
        glass_apps: true,
        shadows: true,
        ..Choices::default()
    });
    let bar = path_bar([Crumb::new("Home", 0), Crumb::new("Docs", 1)]).styled_in(&app_glass);
    let edits = crate::draw::drawn_edits(bar, 400.0, 60.0);
    let glass_count = edits
        .iter()
        .filter(|edit| {
            matches!(
                edit,
                Edit::Node {
                    node: NodeData::Glass(_),
                    ..
                }
            )
        })
        .count();
    let shadow_count = edits
        .iter()
        .filter(|edit| {
            matches!(
                edit,
                Edit::Node {
                    node: NodeData::Shadow(_),
                    ..
                }
            )
        })
        .count();
    assert_eq!(
        glass_count, 1,
        "path_bar must emit only the outer pill glass, never nested glass on the last crumb"
    );
    assert_eq!(
        shadow_count, 1,
        "path_bar must emit only the outer pill shadow, never nested shadow on the last crumb"
    );
}
