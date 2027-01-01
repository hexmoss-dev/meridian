use std::cell::Cell;

use meridian_canvas::Edit;
use meridian_style::{Choices, Style};
use meridian_text::Typesetter;

use super::*;
use crate::{
    draw::{Drawing, Ids, Leaving},
    tree::Node,
};

struct NoFonts;
impl crate::draw::Fonts for NoFonts {
    fn font(
        &mut self,
        _: &mut Typesetter,
        _: &meridian_text::FontData,
        _: &[i16],
    ) -> Option<meridian_canvas::FontId> {
        None
    }
}

struct NoPictures;
impl crate::draw::Pictures for NoPictures {
    fn picture(
        &mut self,
        _: &std::path::Path,
        _: (f32, f32),
        _: bool,
    ) -> Option<(meridian_canvas::ImageId, (u32, u32))> {
        None
    }
}

fn draw_pass<M>(
    root: &mut Node<M>,
    ids: &mut Ids,
    typesetter: &mut Typesetter,
    style: &Style,
) -> Vec<Edit> {
    let mut edits = Vec::new();
    let mut fonts = NoFonts;
    let mut pictures = NoPictures;
    let mut drawing = Drawing {
        typesetter,
        fonts: &mut fonts,
        pictures: &mut pictures,
        ids,
        edits: &mut edits,
        signals: [style.success.color, style.warning.color, style.error.color],
        foreground: style.card.foreground,
        ground: style.dialog.background,
        focus_ring: style.focus_ring(),
        selection: style.selection(),
        link: style.accent.color,
        default_link: style.accent.color,
        transition: None,
        recolor: None,
        parent_fade: None,
        held: false,
        hover_revealed: false,
        afresh: false,
        leaving: Leaving::Allowed,
        mode: crate::draw::DrawMode::default(),
        scale: 1.0,
        now: std::time::Instant::now(),
        blinks_until: None,
        surface: None,
    };
    let _ = drawing.root(root, None);
    ids.sent();
    edits
}

#[test]
fn handle_clamps_values_tracks_peaks_and_notifies_only_on_change() {
    let handle = LevelsHandle::new(4);
    let wakes = Rc::new(Cell::new(0u32));
    let wakes_cb = Rc::clone(&wakes);
    handle.bind(Rc::new(move || wakes_cb.set(wakes_cb.get() + 1)));

    handle.set(&[-0.5, f32::NAN, 0.5, 1.8, 0.9]);
    assert_eq!(handle.values(), vec![0.0, 0.0, 0.5, 1.0]);
    assert_eq!(handle.peaks(), vec![0.0, 0.0, 0.5, 1.0]);
    assert_eq!(wakes.get(), 1);

    handle.set(&[0.0, 0.0, 0.5, 1.0]);
    assert_eq!(wakes.get(), 1, "unchanged heights must not spuriously wake");

    handle.set(&[0.0, 0.0, 0.2, 0.4]);
    assert!((handle.peaks()[2] - 0.47).abs() < 1e-6);
    assert!((handle.peaks()[3] - 0.97).abs() < 1e-6);
    assert_eq!(wakes.get(), 2);

    handle.clear();
    assert_eq!(handle.values(), vec![0.0; 4]);
    assert_eq!(handle.peaks(), vec![0.0; 4]);
    assert_eq!(wakes.get(), 3);
}

#[test]
fn updating_one_bar_emits_only_one_node_edit_and_applies_to_canvas_tree() {
    let handle = LevelsHandle::new(8);
    let style = Style::new(Choices::default());
    let mut view: View<()> = levels(&handle)
        .spacing(4.0)
        .peak_markers(true)
        .min_size(160.0, 48.0)
        .into();
    view.in_style(&style);
    let mut root = Node::new(view);
    let mut typesetter = Typesetter::default();
    root.allocate(
        Place {
            x: 0.0,
            y: 0.0,
            width: 160.0,
            height: 48.0,
        },
        &mut typesetter,
    );
    let mut ids = Ids::default();
    let initial = draw_pass(&mut root, &mut ids, &mut typesetter, &style);
    assert_ne!(initial, [] as [meridian_canvas::Edit; 0]);

    let mut tree: meridian_canvas::Tree = meridian_canvas::Tree::default();
    let mut effects = Vec::new();
    for edit in &initial {
        tree.apply(edit.clone(), &mut effects)
            .expect("initial levels edits valid");
    }

    handle.set(&[0.0, 0.0, 0.75, 0.0, 0.0, 0.0, 0.0, 0.0]);
    let delta = draw_pass(&mut root, &mut ids, &mut typesetter, &style);
    assert_eq!(
        delta.len(),
        2,
        "updating one bar with peak markers must emit only its bar and peak Node edits, got {delta:?}"
    );
    assert!(
        delta.iter().all(|e| matches!(e, Edit::Node { .. })),
        "live bar update must not emit Children or Destroy edits: {delta:?}"
    );
    for edit in &delta {
        tree.apply(edit.clone(), &mut effects)
            .expect("delta levels edits valid");
    }
}

#[test]
fn levels_wire_edits_decode_and_apply_to_renderer_model() {
    let handle = LevelsHandle::new(6);
    let style = Style::new(Choices::default());
    let mut view: View<()> = levels(&handle).min_size(120.0, 40.0).into();
    view.in_style(&style);
    let mut root = Node::new(view);
    let mut typesetter = Typesetter::default();
    root.allocate(
        Place {
            x: 0.0,
            y: 0.0,
            width: 120.0,
            height: 40.0,
        },
        &mut typesetter,
    );
    let mut ids = Ids::default();
    let (root_id, initial) = {
        let mut edits = vec![Edit::Size {
            width: 120,
            height: 40,
        }];
        let mut fonts = NoFonts;
        let mut pictures = NoPictures;
        let mut drawing = Drawing {
            typesetter: &mut typesetter,
            fonts: &mut fonts,
            pictures: &mut pictures,
            ids: &mut ids,
            edits: &mut edits,
            signals: [style.success.color, style.warning.color, style.error.color],
            foreground: style.card.foreground,
            ground: style.dialog.background,
            focus_ring: style.focus_ring(),
            selection: style.selection(),
            link: style.accent.color,
            default_link: style.accent.color,
            transition: None,
            recolor: None,
            parent_fade: None,
            held: false,
            hover_revealed: false,
            afresh: false,
            leaving: Leaving::Allowed,
            mode: crate::draw::DrawMode::default(),
            scale: 1.0,
            now: std::time::Instant::now(),
            blinks_until: None,
            surface: None,
        };
        let (id, _) = drawing.root(&mut root, None);
        edits.push(Edit::Root(Some(id)));
        ids.sent();
        (id, edits)
    };
    assert!(root_id.0.get() > 0);
    handle.set(&[0.2, 0.4, 0.6, 0.8, 1.0, 0.5]);
    let delta = draw_pass(&mut root, &mut ids, &mut typesetter, &style);
    assert_eq!(delta.len(), 6);

    let encode = |edits: &[Edit]| {
        let mut wire = Vec::new();
        for edit in edits {
            edit.write_within_limits(&mut wire);
        }
        wire
    };
    let initial_wire = encode(&initial);
    let decoded_initial: Vec<Edit> = meridian_canvas::Decoder::new(&initial_wire)
        .collect::<Result<_, _>>()
        .expect("initial wire edits decode");
    assert_eq!(decoded_initial.len(), initial.len());
    let delta_wire = encode(&delta);
    let decoded_delta: Vec<Edit> = meridian_canvas::Decoder::new(&delta_wire)
        .collect::<Result<_, _>>()
        .expect("delta wire edits decode");
    assert_eq!(decoded_delta.len(), delta.len());

    #[cfg(feature = "own-drawing")]
    {
        let mut model = meridian_renderer::canvas::model::Model::default();
        let now = std::time::Instant::now();
        let pace = meridian_renderer::canvas::model::Pace::default();
        let (started_init, refused_init) = model.apply(&initial_wire, now, pace);
        assert!(!started_init);
        assert!(refused_init.is_none(), "refused: {refused_init:?}");
        assert_eq!(model.tree.root(), Some(root_id));
        let (started_delta, refused_delta) = model.apply(&delta_wire, now, pace);
        assert!(!started_delta);
        assert!(refused_delta.is_none(), "refused: {refused_delta:?}");
        let children = model.tree.get(root_id).expect("root node").children();
        // 6 tracks + 6 bars = 12 rectangles, bar index 4 has height 1.0 -> 40.0 px.
        assert_eq!(children.len(), 12);
        let full_bar = model.tree.get(children[4 * 2 + 1]).expect("full bar node");
        assert!(matches!(
            full_bar.data,
            NodeData::Rectangle(Rectangle { rect, .. }) if (rect.height - 40.0).abs() < 0.01
        ));
    }
}

#[cfg(feature = "testing")]
#[test]
fn levels_updates_in_place_without_rebuilding_app_body() {
    use crate::{App, Body, Context, Page, testing::AppDriver};

    struct MeterApp {
        handle: LevelsHandle,
        body_calls: Rc<Cell<u32>>,
    }

    impl App for MeterApp {
        type Message = ();

        fn update(&mut self, (): ()) {}

        fn body(&self, _: &Context) -> Body<()> {
            self.body_calls.set(self.body_calls.get() + 1);
            Body::page(Page::new(levels(&self.handle).min_size(160.0, 48.0)).title("Meter"))
        }
    }

    let handle = LevelsHandle::new(8);
    let body_calls = Rc::new(Cell::new(0u32));
    let calls_ref = Rc::clone(&body_calls);
    let handle_ref = handle.clone();
    let mut driver = AppDriver::new(move |_| MeterApp {
        handle: handle_ref,
        body_calls: calls_ref,
    });
    let initial_calls = body_calls.get();
    assert!(initial_calls >= 1);

    for step in 1..=10 {
        let v = step as f32 / 10.0;
        handle.set(&[v, v * 0.5, 1.0 - v, 0.25, v, 0.0, 0.8, 0.3]);
        driver.settle();
    }
    assert_eq!(
        body_calls.get(),
        initial_calls,
        "LevelsHandle::set must not rebuild App::body"
    );
    assert!((handle.values()[0] - 1.0).abs() < f32::EPSILON);
}
