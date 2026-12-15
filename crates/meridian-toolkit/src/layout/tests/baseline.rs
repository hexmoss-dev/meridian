use meridian_text::{Font, Typesetter};

use crate::{
    WidgetLayout, WidgetLook,
    tree::{Node, Place, Shown},
    view::{Align, Axis, Insets, Widget, empty, entry, label, marquee, stack},
};

fn laid_out_with<M>(
    view: impl Into<crate::View<M>>,
    width: f32,
    height: f32,
    typesetter: &mut Typesetter,
) -> Node<M> {
    let mut node = Node::new(view.into());
    node.allocate(
        Place {
            x: 0.0,
            y: 0.0,
            width,
            height,
        },
        typesetter,
    );
    node
}

/// Absolute y-coordinate of the first rendered glyph's baseline in `node`
/// (matching `draw::content`), relative to `origin_y`.
fn rendered_baseline_y<M>(
    node: &mut Node<M>,
    origin_y: f32,
    typesetter: &mut Typesetter,
) -> Option<f32> {
    let y = origin_y + node.place.y;
    match &mut node.shown {
        Shown::Label(text) => {
            let set = text.shown()?;
            let (_, oy) = text.origin(node.place.width, node.place.height, node.layout.align[0])?;
            let glyph_y = set.runs.first()?.glyphs.first()?.y;
            Some(y + oy + glyph_y)
        }
        Shown::RichText(rich) => {
            let set = rich.shown()?;
            let (_, oy) = rich.origin(node.place.width, node.place.height, node.layout.align)?;
            let glyph_y = set.runs.first()?.glyphs.first()?.y;
            Some(y + oy + glyph_y)
        }
        Shown::Entry(field) => {
            let top = field.top(node.place.height, typesetter);
            let set = field.line(typesetter).runs_in_band(None);
            let glyph_y = set.runs.first()?.glyphs.first()?.y;
            Some(y + top + glyph_y)
        }
        _ => node
            .children
            .iter_mut()
            .find_map(|child| rendered_baseline_y(child, y, typesetter)),
    }
}

#[test]
fn heading_and_small_labels_share_baseline_across_scales() {
    for scale in [1.0, 1.25, 1.5, 2.0] {
        let mut typesetter = Typesetter::default();
        typesetter.follow_session("", scale);
        let row = crate::row![
            label::<()>("Documents")
                .font(Font::HEADING)
                .align(Align::Start, Align::Baseline),
            label::<()>("3 items")
                .font(Font::SMALL)
                .align(Align::Start, Align::Baseline),
        ]
        .spacing(6.0);
        let mut node = laid_out_with(row, 300.0, 60.0, &mut typesetter);
        let title_base = rendered_baseline_y(&mut node.children[0], 0.0, &mut typesetter)
            .expect("title baseline");
        let sub_base = rendered_baseline_y(&mut node.children[1], 0.0, &mut typesetter)
            .expect("subtitle baseline");
        assert!(
            (title_base - sub_base).abs() < 0.5,
            "scale={scale}: title baseline ({title_base}) and subtitle baseline ({sub_base}) must align"
        );
        // Smaller font has smaller ascent, so its box shifts down relative to heading.
        assert!(
            node.children[1].place.y > node.children[0].place.y,
            "scale={scale}: smaller label y ({}) should sit below heading y ({})",
            node.children[1].place.y,
            node.children[0].place.y
        );
    }
}

fn assert_children_share_baseline(node: &mut Node<()>, typesetter: &mut Typesetter) {
    let reference =
        rendered_baseline_y(&mut node.children[0], 0.0, typesetter).expect("reference baseline");
    for idx in 1..node.children.len() {
        let got =
            rendered_baseline_y(&mut node.children[idx], 0.0, typesetter).expect("child baseline");
        assert!(
            (got - reference).abs() < 0.5,
            "child {idx} baseline ({got}) must match reference ({reference})"
        );
    }
}

#[test]
fn styled_labels_and_overlays_propagate_baseline() {
    let mut typesetter = Typesetter::default();
    let row = crate::row![
        label::<()>("Documents")
            .font(Font::HEADING)
            .ellipsize()
            .align(Align::Center, Align::Baseline),
        label::<()>("Dimmed")
            .font(Font::SMALL)
            .opacity(0.6)
            .ellipsize()
            .align(Align::Center, Align::Baseline),
        crate::overlay![label::<()>("Padded").font(Font::SMALL)]
            .padding(Insets::y(6))
            .align(Align::Start, Align::Baseline),
        label::<()>("Margin")
            .font(Font::SMALL)
            .margin(Insets::default().top(5).bottom(3))
            .align(Align::Start, Align::Baseline),
        crate::overlay![
            label::<()>("Pill")
                .font(Font::SMALL)
                .align(Align::Center, Align::Center)
        ]
        .min_size(0.0, 34.0)
        .align(Align::Start, Align::Baseline),
    ]
    .spacing(6.0);
    let mut node = laid_out_with(row, 600.0, 80.0, &mut typesetter);
    assert_children_share_baseline(&mut node, &mut typesetter);
}

#[test]
fn containers_rich_text_and_entries_propagate_baseline() {
    let mut typesetter = Typesetter::default();
    let row = crate::row![
        label::<()>("Documents")
            .font(Font::HEADING)
            .align(Align::Start, Align::Baseline),
        marquee(label::<()>("Marquee").font(Font::SMALL), 80.0)
            .align(Align::Start, Align::Baseline),
        stack(
            "a",
            [label::<()>("Stacked")
                .font(Font::SMALL)
                .key("a")
                .align(Align::Start, Align::Center)],
        )
        .align(Align::Start, Align::Baseline),
        crate::rich_text::rich_text(vec![crate::rich_text::RichRun::text("Rich")])
            .font(Font::SMALL)
            .align(Align::Start, Align::Baseline),
        crate::button("Btn").align(Align::Start, Align::Baseline),
        crate::row![
            label::<()>("Nested")
                .font(Font::SMALL)
                .align(Align::Start, Align::Baseline),
        ]
        .padding(Insets::y(4))
        .align(Align::Start, Align::Baseline),
        crate::column![
            label::<()>("First")
                .font(Font::SMALL)
                .align(Align::Start, Align::Start),
            label::<()>("Second")
                .font(Font::SMALL)
                .align(Align::Start, Align::Start),
        ]
        .align(Align::Start, Align::Baseline),
        entry::<()>("Field")
            .font(Font::SMALL)
            .align(Align::Start, Align::Baseline),
    ]
    .spacing(6.0);
    let mut node = laid_out_with(row, 900.0, 80.0, &mut typesetter);
    assert_children_share_baseline(&mut node, &mut typesetter);
}

#[test]
fn row_height_expands_for_tall_ascent_plus_deep_descent_without_clipping() {
    let mut typesetter = Typesetter::default();
    let make_row = || {
        crate::row![
            label::<()>("Tall")
                .font(Font::LARGE_TITLE)
                .margin(Insets::default().top(8))
                .align(Align::Start, Align::Baseline),
            label::<()>("Deep")
                .font(Font::SMALL)
                .margin(Insets::default().bottom(24))
                .align(Align::Start, Align::Baseline),
        ]
        .spacing(6.0)
        .align(Align::Start, Align::Start)
    };

    let mut measured_node = Node::new(make_row().into());
    let (least_h, nat_h) = measured_node.measure(Axis::Down, Some(300.0), &mut typesetter);
    let tall_h = measured_node.children[0]
        .measure(Axis::Down, None, &mut typesetter)
        .1;
    let deep_h = measured_node.children[1]
        .measure(Axis::Down, None, &mut typesetter)
        .1;
    assert!(
        nat_h > tall_h.max(deep_h),
        "baseline union height ({nat_h}) must exceed individual heights ({tall_h}, {deep_h})"
    );
    assert_eq!(least_h, nat_h);

    let mut node = laid_out_with(make_row(), 300.0, 200.0, &mut typesetter);
    assert_eq!(node.place.height, nat_h);
    let tall_base =
        rendered_baseline_y(&mut node.children[0], 0.0, &mut typesetter).expect("tall baseline");
    let deep_base =
        rendered_baseline_y(&mut node.children[1], 0.0, &mut typesetter).expect("deep baseline");
    assert!(
        (tall_base - deep_base).abs() < 0.5,
        "tall ({tall_base}) and deep ({deep_base}) baselines must match"
    );
    let deep_margin_bottom = node.children[1].place.y
        + node.children[1].place.height
        + node.children[1].layout.margin.bottom;
    assert!(
        deep_margin_bottom <= node.place.height + 0.5,
        "deep child bottom ({deep_margin_bottom}) must fit inside row height ({})",
        node.place.height
    );
}

#[test]
fn non_baseline_siblings_keep_their_vertical_alignment() {
    let mut typesetter = Typesetter::default();
    let row = crate::row![
        empty::<()>()
            .min_size(12.0, 10.0)
            .align(Align::Start, Align::Start),
        empty::<()>()
            .min_size(12.0, 10.0)
            .align(Align::Start, Align::Center),
        empty::<()>()
            .min_size(12.0, 10.0)
            .align(Align::Start, Align::End),
        empty::<()>()
            .min_size(12.0, 10.0)
            .align(Align::Start, Align::Fill),
        label::<()>("Title")
            .font(Font::HEADING)
            .align(Align::Start, Align::Baseline),
        label::<()>("Sub")
            .font(Font::SMALL)
            .align(Align::Start, Align::Baseline),
    ]
    .spacing(4.0);
    let mut node = laid_out_with(row, 300.0, 50.0, &mut typesetter);
    assert_eq!(node.children[0].place.y, 0.0);
    assert_eq!(node.children[1].place.y, 20.0);
    assert_eq!(node.children[2].place.y, 40.0);
    assert_eq!(node.children[3].place.y, 0.0);
    assert_eq!(node.children[3].place.height, 50.0);
    let title_base =
        rendered_baseline_y(&mut node.children[4], 0.0, &mut typesetter).expect("title baseline");
    let sub_base =
        rendered_baseline_y(&mut node.children[5], 0.0, &mut typesetter).expect("sub baseline");
    assert!((title_base - sub_base).abs() < 0.5);
    // Baseline group is centered inside the 50px row.
    assert!(node.children[4].place.y > 0.0);
}

#[test]
fn baseline_falls_back_to_start_on_horizontal_axis_and_columns() {
    let mut typesetter = Typesetter::default();
    let col = crate::column![
        label::<()>("First")
            .font(Font::HEADING)
            .align(Align::Baseline, Align::Baseline),
        label::<()>("Second")
            .font(Font::SMALL)
            .align(Align::Baseline, Align::Baseline),
    ];
    let node = laid_out_with(col, 200.0, 100.0, &mut typesetter);
    assert_eq!(node.children[0].place.x, 0.0);
    assert_eq!(node.children[1].place.x, 0.0);
    assert_eq!(node.children[0].place.y, 0.0);
}

#[test]
fn nested_baseline_containers_reuse_cached_baseline_between_measure_and_allocate() {
    let mut typesetter = Typesetter::default();
    let build = |col_font: Font, wrap: bool| {
        let row_label = label::<()>("Nested row").font(Font::SMALL);
        let row_label = if wrap { row_label.wrap() } else { row_label };
        let col_top = label::<()>("Top line").font(col_font);
        let col_top = if wrap { col_top.wrap() } else { col_top };
        crate::row![
            label::<()>("Title")
                .font(Font::HEADING)
                .align(Align::Start, Align::Baseline),
            crate::row![
                empty::<()>()
                    .min_size(14.0, 14.0)
                    .align(Align::Start, Align::Center),
                row_label.align(Align::Start, Align::Baseline),
            ]
            .spacing(4.0)
            .expand_width()
            .align(Align::Fill, Align::Baseline),
            crate::column![
                col_top.align(Align::Start, Align::Start),
                label::<()>("Bottom line")
                    .font(Font::SMALL)
                    .align(Align::Start, Align::Start),
            ]
            .expand_width()
            .align(Align::Fill, Align::Baseline),
        ]
        .spacing(6.0)
    };

    for (wrap, expected_measure_distributes) in [(false, 1), (true, 2)] {
        let mut node = Node::new(build(Font::SMALL, wrap).into());
        let _ = crate::layout::baseline::take_baseline_distributes();
        let (_, nat_h) = node.measure(Axis::Down, Some(400.0), &mut typesetter);
        assert_eq!(
            crate::layout::baseline::take_baseline_distributes(),
            expected_measure_distributes,
            "wrap={wrap}: unexpected distribute count during measure"
        );

        node.allocate(
            Place {
                x: 0.0,
                y: 0.0,
                width: 400.0,
                height: nat_h.max(60.0),
            },
            &mut typesetter,
        );
        assert_eq!(
            crate::layout::baseline::take_baseline_distributes(),
            0,
            "wrap={wrap}: allocate must reuse cached baselines"
        );
        assert_children_share_baseline(&mut node, &mut typesetter);

        // Updating a child's font invalidates cached baselines and re-aligns cleanly.
        node.update(build(Font::LARGE_TITLE, wrap).into(), &mut Vec::new());
        let _ = crate::layout::baseline::take_baseline_distributes();
        let (_, taller_h) = node.measure(Axis::Down, Some(400.0), &mut typesetter);
        assert!(
            taller_h > nat_h,
            "wrap={wrap}: larger font should increase row height: {taller_h} vs {nat_h}"
        );
        assert_eq!(
            crate::layout::baseline::take_baseline_distributes(),
            expected_measure_distributes
        );

        node.allocate(
            Place {
                x: 0.0,
                y: 0.0,
                width: 400.0,
                height: taller_h.max(60.0),
            },
            &mut typesetter,
        );
        assert_eq!(crate::layout::baseline::take_baseline_distributes(), 0);
        assert_children_share_baseline(&mut node, &mut typesetter);
    }
}

#[test]
fn baseline_cache_entries_do_not_evict_size_entries() {
    let mut typesetter = Typesetter::default();
    let mut node = Node::<()>::new(
        label("one two three four five six seven eight nine ten")
            .wrap()
            .into(),
    );
    for width in [80.0_f32, 120.0, 160.0, 200.0] {
        let _ = node.measure(Axis::Down, Some(width), &mut typesetter);
    }
    for width in [80.0_f32, 120.0, 160.0, 200.0, 240.0] {
        assert!(node.baseline(Some(width), &mut typesetter).is_some());
    }
    let size_entries = node
        .measured
        .iter()
        .filter(|entry| matches!(entry, crate::tree::Measured::Size { .. }))
        .count();
    let baseline_entries = node
        .measured
        .iter()
        .filter(|entry| matches!(entry, crate::tree::Measured::Baseline { .. }))
        .count();
    assert_eq!(size_entries, crate::layout::MEASURES);
    assert_eq!(baseline_entries, crate::layout::MEASURES);
}
