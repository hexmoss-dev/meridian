use std::{cell::Cell, rc::Rc};

use meridian_text::Typesetter;

use super::*;
use crate::{
    Widget, WidgetLayout,
    view::{empty, lazy_grid, lazy_list},
};

#[test]
fn lay_out_cells_skips_rebuild_within_same_row_range() {
    let builds = Rc::new(Cell::new(0usize));
    let count = Rc::clone(&builds);
    let view = lazy_grid(4, 40, (40.0, 40.0), move |at| {
        count.set(count.get() + 1);
        empty::<()>().min_size(40.0, 40.0).key(at)
    });
    let mut node = Node::new(view.into());
    let Shown::LazyGrid(lazy) = &mut node.shown else {
        unreachable!("lazy grid");
    };
    lazy.laid_columns = 4;

    let win1 = Some((Axis::Down, 0.0, 80.0));
    lay_out_cells(lazy, &mut node.children, &mut node.dropped, win1);
    assert_eq!(lazy.built, vec![0, 1, 2, 3, 4, 5, 6, 7]);
    assert_eq!(builds.get(), 8);
    let children_ptr = node.children.as_ptr();
    let built_ptr = lazy.built.as_ptr();

    // Sub-row shift within rows 0..2 keeps the same cells without draining.
    let win2 = Some((Axis::Down, 10.0, 75.0));
    lay_out_cells(lazy, &mut node.children, &mut node.dropped, win2);
    assert_eq!(node.children.as_ptr(), children_ptr);
    assert_eq!(lazy.built.as_ptr(), built_ptr);
    assert_eq!(builds.get(), 8);
    assert!(node.dropped.is_empty());
    assert_eq!(
        lazy.laid_window,
        Some((Axis::Down, 10.0_f32.to_bits(), 75.0_f32.to_bits()))
    );

    // Changing raised reorders the raised cell to the end.
    lazy.raised = Some(2);
    lay_out_cells(lazy, &mut node.children, &mut node.dropped, win2);
    assert_eq!(lazy.built.last(), Some(&2));
    assert_eq!(lazy.laid_raised, Some(2));

    // Setting rebuild invokes the cell builder for kept cells.
    lazy.rebuild = true;
    lay_out_cells(lazy, &mut node.children, &mut node.dropped, win2);
    assert!(!lazy.rebuild);
    assert_eq!(builds.get(), 16);

    // Shifting into a different row range builds the newly visible row and drops the old one.
    let win3 = Some((Axis::Down, 40.0, 120.0));
    lay_out_cells(lazy, &mut node.children, &mut node.dropped, win3);
    assert_eq!(lazy.built, vec![4, 5, 6, 7, 8, 9, 10, 11]);
    assert_eq!(node.dropped.len(), 4);
}

#[test]
fn lay_out_rows_skips_drain_within_same_row_range() {
    let builds = Rc::new(Cell::new(0usize));
    let count = Rc::clone(&builds);
    let view = lazy_list(30, 40.0, move |at| {
        count.set(count.get() + 1);
        empty::<()>().min_size(100.0, 40.0).key(at)
    });
    let mut node = Node::new(view.into());
    let mut typesetter = Typesetter::default();
    let Shown::LazyList(lazy) = &mut node.shown else {
        unreachable!("lazy list");
    };

    let win1 = Some((Axis::Down, 0.0, 80.0));
    lay_out_rows(
        lazy,
        &mut node.children,
        &mut node.dropped,
        win1,
        200.0,
        &mut typesetter,
    );
    let initial_built = lazy.built.clone();
    let initial_builds = builds.get();
    let children_ptr = node.children.as_ptr();
    let built_ptr = lazy.built.as_ptr();

    // Small shift keeping the same visible_range preserves Vec buffers and skips rebuild.
    let win2 = Some((Axis::Down, 5.0, 75.0));
    lay_out_rows(
        lazy,
        &mut node.children,
        &mut node.dropped,
        win2,
        200.0,
        &mut typesetter,
    );
    assert_eq!(lazy.built, initial_built);
    assert_eq!(node.children.as_ptr(), children_ptr);
    assert_eq!(lazy.built.as_ptr(), built_ptr);
    assert_eq!(builds.get(), initial_builds);
    assert!(node.dropped.is_empty());
    assert_eq!(
        lazy.laid_window,
        Some((Axis::Down, 5.0_f32.to_bits(), 75.0_f32.to_bits()))
    );

    // Explicit rebuild re-invokes builder on all visible rows.
    lazy.rebuild = true;
    lay_out_rows(
        lazy,
        &mut node.children,
        &mut node.dropped,
        win2,
        200.0,
        &mut typesetter,
    );
    assert!(!lazy.rebuild);
    assert_eq!(builds.get(), initial_builds * 2);

    // Moving into a later row range updates built rows and drops scrolled-off rows.
    let win3 = Some((Axis::Down, 400.0, 480.0));
    lay_out_rows(
        lazy,
        &mut node.children,
        &mut node.dropped,
        win3,
        200.0,
        &mut typesetter,
    );
    assert_ne!(lazy.built, initial_built);
    assert!(!node.dropped.is_empty());
}

#[test]
fn nested_lazy_list_inside_column_in_scroll_virtualizes_and_follows_scroll() {
    let view = crate::view::scroll(
        Axis::Down,
        crate::column![
            empty::<()>().min_size(200.0, 100.0),
            lazy_list(200, 40.0, |at| empty::<()>().min_size(200.0, 40.0).key(at)),
        ],
    );
    let mut root = Node::new(view.into());
    let mut typesetter = Typesetter::default();
    let viewport = Place {
        x: 0.0,
        y: 0.0,
        width: 200.0,
        height: 200.0,
    };
    root.allocate_root(viewport, &mut typesetter);

    let initial_built = {
        let list = &root.children[0].children[1];
        let Shown::LazyList(lazy) = &list.shown else {
            unreachable!("nested lazy list");
        };
        assert!(
            lazy.built.len() < 20,
            "expected virtualized subset, got {} built rows",
            lazy.built.len()
        );
        assert!(lazy.built.contains(&0));
        lazy.built.clone()
    };

    if let Shown::Scroll(scrolled) = &mut root.shown {
        scrolled.offset = 1000.0;
    }
    root.allocate_root(viewport, &mut typesetter);

    let list = &root.children[0].children[1];
    let Shown::LazyList(lazy) = &list.shown else {
        unreachable!("nested lazy list");
    };
    assert!(lazy.built.len() < 20);
    assert_ne!(lazy.built, initial_built);
    assert!(lazy.built.contains(&22));
}

#[test]
fn nested_lazy_grid_inside_overlay_and_stack_in_scroll_virtualizes() {
    let view = crate::view::scroll(
        Axis::Down,
        crate::overlay![crate::view::stack(
            "grid",
            [lazy_grid(2, 400, (50.0, 50.0), |at| {
                empty::<()>().min_size(50.0, 50.0).key(at)
            })
            .key("grid")]
        )],
    );
    let mut root = Node::new(view.into());
    let mut typesetter = Typesetter::default();
    root.allocate_root(
        Place {
            x: 0.0,
            y: 0.0,
            width: 120.0,
            height: 200.0,
        },
        &mut typesetter,
    );

    let grid = &root.children[0].children[0].children[0];
    let Shown::LazyGrid(lazy) = &grid.shown else {
        unreachable!("nested lazy grid");
    };
    assert!(
        lazy.built.len() <= 10,
        "expected virtualized cells, got {}",
        lazy.built.len()
    );
}

#[test]
fn lazy_rows_resize_skips_reconvergence_when_heights_match() {
    let mut typesetter = Typesetter::default();
    let win = Some((Axis::Down, 0.0, 240.0));

    let mut estimated_node =
        Node::new(lazy_list(40, 40.0, |at| empty::<()>().min_size(0.0, 40.0).key(at)).into());
    let Shown::LazyList(lazy) = &mut estimated_node.shown else {
        unreachable!("lazy list");
    };
    lay_out_rows(
        lazy,
        &mut estimated_node.children,
        &mut estimated_node.dropped,
        win,
        400.0,
        &mut typesetter,
    );
    assert!(!lazy.heights_changed);
    lay_out_rows(
        lazy,
        &mut estimated_node.children,
        &mut estimated_node.dropped,
        win,
        380.0,
        &mut typesetter,
    );
    assert!(
        !lazy.heights_changed,
        "constant rows matching estimated must not flag heights_changed on width resize"
    );

    let mut taller_node =
        Node::new(lazy_list(40, 40.0, |at| empty::<()>().min_size(0.0, 60.0).key(at)).into());
    let Shown::LazyList(lazy) = &mut taller_node.shown else {
        unreachable!("lazy list");
    };
    for width in [400.0_f32, 390.0_f32] {
        lay_out_rows(
            lazy,
            &mut taller_node.children,
            &mut taller_node.dropped,
            win,
            width,
            &mut typesetter,
        );
        lazy.heights_changed = false;
    }
    for width in [380.0_f32, 370.0_f32] {
        lay_out_rows(
            lazy,
            &mut taller_node.children,
            &mut taller_node.dropped,
            win,
            width,
            &mut typesetter,
        );
        assert!(
            !lazy.heights_changed,
            "width={width}: unchanged non-estimated row heights must not flag heights_changed"
        );
    }
}

#[test]
fn lazy_rows_resize_reconverges_when_wrapped_rows_grow() {
    let mut typesetter = Typesetter::default();
    let text = "Long wrapping row label that spans multiple lines once the viewport narrows";
    let view: crate::view::View<()> = crate::view::scroll(
        Axis::Down,
        lazy_list(20, 40.0, move |at| crate::view::label(text).wrap().key(at)),
    )
    .into();
    let mut root = Node::new(view);
    root.allocate_root(
        Place {
            x: 0.0,
            y: 0.0,
            width: 600.0,
            height: 200.0,
        },
        &mut typesetter,
    );
    let wide_most = match &root.shown {
        Shown::Scroll(scrolled) => scrolled.most,
        _ => unreachable!("scroll root"),
    };
    let wide_row_height = root.children[0].children[0].place.height;

    root.allocate_root(
        Place {
            x: 0.0,
            y: 0.0,
            width: 120.0,
            height: 200.0,
        },
        &mut typesetter,
    );
    let narrow_most = match &root.shown {
        Shown::Scroll(scrolled) => scrolled.most,
        _ => unreachable!("scroll root"),
    };
    let narrow_row_height = root.children[0].children[0].place.height;
    assert!(
        narrow_row_height > wide_row_height + 5.0,
        "wrapped row must grow when narrowed: wide={wide_row_height} narrow={narrow_row_height}"
    );
    assert!(
        narrow_most > wide_most + 5.0,
        "scroll extent must re-converge when wrapped rows grow: wide={wide_most} narrow={narrow_most}"
    );
}

#[test]
fn lazy_rows_converge_completely_when_estimated_height_exceeds_actual_rows() {
    let mut typesetter = Typesetter::default();
    let view: crate::view::View<()> = crate::view::scroll(
        Axis::Down,
        lazy_list(40, 120.0, |at| empty::<()>().min_size(200.0, 20.0).key(at)),
    )
    .into();
    let mut root = Node::new(view);
    root.allocate_root(
        Place {
            x: 0.0,
            y: 0.0,
            width: 400.0,
            height: 240.0,
        },
        &mut typesetter,
    );
    let Shown::LazyList(lazy) = &root.children[0].shown else {
        unreachable!("lazy list");
    };
    assert!(
        !lazy.heights_changed,
        "lazy list must finish converging within a single allocate_root"
    );
    let covered_bottom = lazy
        .built
        .last()
        .map_or(0.0, |&last| lazy.offset_of(last) + lazy.row_height(last));
    assert!(
        covered_bottom >= 240.0,
        "visible rows must fill viewport height: covered_bottom={covered_bottom}, built={:?}",
        lazy.built
    );
    assert!(
        (root.children[0].place.height - lazy.total_height()).abs() < 0.5,
        "scroll content height must match converged total_height: place={} total={}",
        root.children[0].place.height,
        lazy.total_height()
    );
}

#[test]
fn lazy_rows_scrolled_width_resize_keeps_viewport_populated_without_phantom_overflow() {
    let mut typesetter = Typesetter::default();
    let text = "Long wrapping row label that spans multiple lines once the viewport narrows";
    let view: crate::view::View<()> = crate::view::scroll(
        Axis::Down,
        lazy_list(30, 40.0, move |at| crate::view::label(text).wrap().key(at)),
    )
    .into();
    let mut root = Node::new(view);
    root.allocate_root(
        Place {
            x: 0.0,
            y: 0.0,
            width: 500.0,
            height: 200.0,
        },
        &mut typesetter,
    );
    if let Shown::Scroll(scrolled) = &mut root.shown {
        scrolled.offset = 300.0;
    }
    root.allocate_root(
        Place {
            x: 0.0,
            y: 0.0,
            width: 500.0,
            height: 200.0,
        },
        &mut typesetter,
    );
    // Resize width while scrolled down into the list.
    root.allocate_root(
        Place {
            x: 0.0,
            y: 0.0,
            width: 140.0,
            height: 200.0,
        },
        &mut typesetter,
    );
    let offset = match &root.shown {
        Shown::Scroll(scrolled) => scrolled.offset,
        _ => unreachable!("scroll root"),
    };
    let Shown::LazyList(lazy) = &root.children[0].shown else {
        unreachable!("lazy list");
    };
    assert!(!lazy.heights_changed);
    let first_top = lazy
        .built
        .first()
        .map_or(f32::INFINITY, |&i| lazy.offset_of(i));
    let last_bottom = lazy
        .built
        .last()
        .map_or(0.0, |&i| lazy.offset_of(i) + lazy.row_height(i));
    assert!(
        first_top <= offset + 0.5 && last_bottom >= offset + 200.0 - 0.5,
        "materialized rows must cover scrolled viewport [{offset}..{}], got [{first_top}..{last_bottom}]",
        offset + 200.0
    );

    // Subpixel overflow (< 0.5 px) after lazy convergence must not create a scrollbar.
    let subpixel_view: crate::view::View<()> = crate::view::scroll(
        Axis::Down,
        lazy_list(4, 40.0, |at| empty::<()>().min_size(100.0, 50.05).key(at)),
    )
    .into();
    let mut subpixel_root = Node::new(subpixel_view);
    subpixel_root.allocate_root(
        Place {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 200.0,
        },
        &mut typesetter,
    );
    let Shown::Scroll(scrolled) = &subpixel_root.shown else {
        unreachable!("scroll root");
    };
    assert_eq!(
        scrolled.most, 0.0,
        "subpixel overflow < 0.5 must snap to 0.0 without spawning a scrollbar"
    );
}

#[test]
fn reveal_sight_and_start_clear_floating_covered_header_when_content_lacks_top_margin() {
    let mut typesetter = Typesetter::default();
    let viewport = Place {
        x: 0.0,
        y: 0.0,
        width: 240.0,
        height: 200.0,
    };
    let make_rows = || {
        let rows: Vec<crate::view::View<()>> = (0usize..10)
            .map(|i| empty::<()>().min_size(240.0, 40.0).key(i))
            .collect();
        crate::view::column(rows)
    };

    // RevealMode::Sight with covered(48) and zero content top margin must scroll
    // an item partially/fully behind the floating header down to y = 48.
    let view: crate::view::View<()> =
        crate::view::View::from(crate::view::scroll(Axis::Down, make_rows())).covered(48.0);
    let mut root = Node::new(view);
    root.allocate_root(viewport, &mut typesetter);
    if let Shown::Scroll(scrolled) = &mut root.shown {
        scrolled.offset = 180.0;
    }
    root.allocate_root(viewport, &mut typesetter);
    // Row 5 spans y = [200..240] in content space, currently at viewport y = 20 (behind 48 px header).
    root.children[0].children[5].reveal = true;
    root.children[0].children[5].sum();
    root.children[0].sum();
    root.sum();
    root.allocate_root(viewport, &mut typesetter);
    let sight_target = match &root.shown {
        Shown::Scroll(scrolled) => scrolled.glide.map_or(scrolled.offset, |glide| glide.to),
        _ => unreachable!("scroll root"),
    };
    assert!(
        (sight_target - 152.0).abs() < 0.5,
        "RevealMode::Sight must clear 48 px covered header (expected 152.0, got {sight_target})"
    );

    // RevealMode::Start with covered(48) and zero content top margin places row 5 at y = 48.
    let start_view: crate::view::View<()> =
        crate::view::View::from(crate::view::scroll(Axis::Down, make_rows())).covered(48.0);
    let mut start_root = Node::new(start_view);
    assert!(start_root.reveal_keyed(crate::view::Key::of(5usize), false));
    start_root.allocate_root(viewport, &mut typesetter);
    let start_offset = match &start_root.shown {
        Shown::Scroll(scrolled) => scrolled.offset,
        _ => unreachable!("scroll root"),
    };
    assert!(
        (start_offset - 152.0).abs() < 0.5,
        "RevealMode::Start must clear 48 px covered header (expected 152.0, got {start_offset})"
    );

    // Partial content top margin (16 px under 48 px covered header -> 32 px deficit).
    let partial_view: crate::view::View<()> = crate::view::View::from(crate::view::scroll(
        Axis::Down,
        make_rows().margin(crate::view::Insets {
            top: 16.0,
            ..crate::view::Insets::default()
        }),
    ))
    .covered(48.0);
    let mut partial_root = Node::new(partial_view);
    assert!(partial_root.reveal_keyed(crate::view::Key::of(5usize), false));
    partial_root.allocate_root(viewport, &mut typesetter);
    let partial_offset = match &partial_root.shown {
        Shown::Scroll(scrolled) => scrolled.offset,
        _ => unreachable!("scroll root"),
    };
    assert!(
        (partial_offset - 168.0).abs() < 0.5,
        "partial margin must subtract only the 32 px deficit (expected 168.0, got {partial_offset})"
    );

    // scroll_insets(48, 0) (used by Table::top_clearance) sets both covered=48 and
    // content.margin.top=48 (deficit = 0), keeping row 5 at offset 200 -> y = 48.
    let inset_view: crate::view::View<()> = crate::view::scroll(Axis::Down, make_rows())
        .scroll_insets(48.0, 0.0)
        .into();
    let mut inset_root = Node::new(inset_view);
    assert!(inset_root.reveal_keyed(crate::view::Key::of(5usize), false));
    inset_root.allocate_root(viewport, &mut typesetter);
    let inset_offset = match &inset_root.shown {
        Shown::Scroll(scrolled) => scrolled.offset,
        _ => unreachable!("scroll root"),
    };
    assert!(
        (inset_offset - 200.0).abs() < 0.5,
        "scroll_insets / Table::top_clearance must preserve offset 200.0, got {inset_offset}"
    );
}

#[test]
fn keyed_lazy_list_preserves_focus_across_row_reorder() {
    use crate::{App, Body, Context, Page, WidgetInput, button, testing::AppDriver, view::scroll};

    struct ReorderLazyApp {
        items: Rc<Vec<u32>>,
    }

    impl App for ReorderLazyApp {
        type Message = bool;

        fn update(&mut self, swap: bool) {
            if swap {
                let mut next = (*self.items).clone();
                next.swap(0, 1);
                self.items = Rc::new(next);
            }
        }

        fn body(&self, _cx: &Context) -> Body<bool> {
            let items = Rc::clone(&self.items);
            let list = lazy_list(items.len(), 40.0, move |at| {
                let id = items[at];
                button(format!("Row {id}"))
                    .on_press(false)
                    .min_size(0.0, 40.0)
                    .key(("lazy-item", id))
            });
            Body::page(Page::new(scroll(Axis::Down, list).expand()))
        }
    }

    let mut driver = AppDriver::with_size(400.0, 300.0, |_| ReorderLazyApp {
        items: Rc::new(vec![1, 2, 3, 4]),
    });
    driver.focus("Row 2");
    assert_eq!(driver.focused().as_deref(), Some("Row 2"));
    driver.send(true);
    assert_eq!(
        driver.focused().as_deref(),
        Some("Row 2"),
        "focus must follow the keyed lazy_list row across index shift"
    );
}

#[test]
fn non_finite_child_controls_and_dimensions_do_not_panic_scrolled_layout() {
    use crate::{
        controls::{level, level_slider, progress, slider, volume_slider},
        paint,
        view::scroll,
    };

    let mut typesetter = Typesetter::default();
    let viewport = Place {
        x: 0.0,
        y: 0.0,
        width: 320.0,
        height: 200.0,
    };

    let controls_view: crate::view::View<()> = scroll(
        Axis::Down,
        crate::column![
            slider(f32::NAN, |_, _| ()),
            volume_slider(f32::NAN, f32::NAN, f32::NAN, |_, _| ()),
            level_slider(
                (empty(), "Volume".to_owned()),
                None,
                (f32::NAN, f32::NAN),
                36.0,
                |_, _| (),
            ),
            level(
                (empty(), "Level".to_owned()),
                (f32::NAN, f32::NAN),
                36.0,
                |_, _| ()
            ),
            progress(paint::ACCENT, f32::NAN),
            empty().width_fraction(f32::NAN),
        ],
    )
    .into();
    let mut controls_root = Node::new(controls_view);
    controls_root.allocate_root(viewport, &mut typesetter);
    let Shown::Scroll(controls_scrolled) = &controls_root.shown else {
        unreachable!("scroll root");
    };
    assert!(controls_scrolled.most.is_finite());

    let inf_height_view: crate::view::View<()> =
        scroll(Axis::Down, empty::<()>().min_size(100.0, f32::INFINITY)).into();
    let mut inf_root = Node::new(inf_height_view);
    inf_root.allocate_root(viewport, &mut typesetter);
    let Shown::Scroll(inf_scrolled) = &inf_root.shown else {
        unreachable!("scroll root");
    };
    assert_eq!(inf_scrolled.most, 0.0);

    let nan_viewport = Place {
        x: 0.0,
        y: 0.0,
        width: 320.0,
        height: f32::NAN,
    };
    let nan_view: crate::view::View<()> =
        scroll(Axis::Down, empty::<()>().min_size(100.0, 400.0)).into();
    let mut nan_root = Node::new(nan_view);
    let Shown::Scroll(nan_scrolled) = &mut nan_root.shown else {
        unreachable!("scroll root");
    };
    lay_out_scrolled(
        nan_scrolled,
        &mut nan_root.children,
        nan_viewport,
        &mut typesetter,
    );
    assert_eq!(nan_scrolled.most, 0.0);
}

fn scroll_offset_of<M>(node: &Node<M>) -> f32 {
    match &node.shown {
        Shown::Scroll(scrolled) => scrolled.offset,
        _ => unreachable!("scroll root"),
    }
}

fn assert_jump_wins_over_initial_lazy_seek(
    kind: &str,
    make: &dyn Fn(Option<(f32, u64)>, usize, u64) -> crate::view::View<()>,
) {
    let mut typesetter = Typesetter::default();
    let viewport = Place {
        x: 0.0,
        y: 0.0,
        width: 240.0,
        height: 200.0,
    };
    let mut gone = Vec::new();
    let mut root = Node::new(make(Some((420.0, 1)), 0, 7));
    root.allocate_root(viewport, &mut typesetter);
    assert!(
        (scroll_offset_of(&root) - 420.0).abs() < 0.5,
        "{kind}: jump_to on fresh mount must win over initial scroll_into_view, got {}",
        scroll_offset_of(&root)
    );

    root.update(make(Some((420.0, 1)), 0, 7), &mut gone);
    root.allocate_root(viewport, &mut typesetter);
    assert!(
        (scroll_offset_of(&root) - 420.0).abs() < 0.5,
        "{kind}: unchanged stepped generation must stay at restored offset, got {}",
        scroll_offset_of(&root)
    );

    root.update(make(Some((420.0, 1)), 2, 8), &mut gone);
    root.allocate_root(viewport, &mut typesetter);
    assert!(
        scroll_offset_of(&root) < 100.0,
        "{kind}: subsequent stepped change must still scroll cursor into view, got {}",
        scroll_offset_of(&root)
    );

    let mut without_jump = Node::new(make(None, 40, 1));
    without_jump.allocate_root(viewport, &mut typesetter);
    assert!(
        scroll_offset_of(&without_jump) > 200.0,
        "{kind}: fresh mount without explicit offset target must still reveal cursor, got {}",
        scroll_offset_of(&without_jump)
    );
}

#[test]
fn jump_to_on_mount_wins_over_initial_lazy_scroll_into_view_and_consumes_generation() {
    let build_grid = |jump: Option<(f32, u64)>, cursor: usize, stepped: u64| {
        let grid = lazy_grid(2, 100, (100.0, 40.0), |_| {
            empty::<()>().min_size(100.0, 40.0)
        })
        .scroll_into_view(cursor, cursor, stepped);
        let scroller = crate::view::scroll(Axis::Down, grid);
        match jump {
            Some((offset, generation)) => scroller.jump_to(offset, generation).into(),
            None => scroller.into(),
        }
    };
    let build_list = |jump: Option<(f32, u64)>, cursor: usize, stepped: u64| {
        let list = lazy_list(100, 40.0, |_| empty::<()>().min_size(240.0, 40.0))
            .scroll_into_view(cursor, cursor, stepped);
        let scroller = crate::view::scroll(Axis::Down, list);
        match jump {
            Some((offset, generation)) => scroller.jump_to(offset, generation).into(),
            None => scroller.into(),
        }
    };
    assert_jump_wins_over_initial_lazy_seek("lazy_grid", &build_grid);
    assert_jump_wins_over_initial_lazy_seek("lazy_list", &build_list);
}

#[test]
fn jump_to_with_remounted_inner_lazy_grid_preserves_restored_offset() {
    let mut typesetter = Typesetter::default();
    let viewport = Place {
        x: 0.0,
        y: 0.0,
        width: 240.0,
        height: 200.0,
    };
    let build = |tab: u64, saved: f32, stepped: u64| -> crate::view::View<()> {
        let grid = lazy_grid(2, 100, (100.0, 40.0), |_| {
            empty::<()>().min_size(100.0, 40.0)
        })
        .scroll_into_view(0, 0, stepped)
        .key(("tab-grid", tab));
        crate::view::scroll(Axis::Down, grid)
            .jump_to(saved, tab)
            .key("shared-scroll")
            .into()
    };

    let mut gone = Vec::new();
    let mut root = Node::new(build(1, 0.0, 0));
    root.allocate_root(viewport, &mut typesetter);
    assert!(scroll_offset_of(&root).abs() < 0.5);

    root.update(build(2, 360.0, 5), &mut gone);
    root.allocate_root(viewport, &mut typesetter);
    assert!(
        (scroll_offset_of(&root) - 360.0).abs() < 0.5,
        "remounting inner lazy grid alongside jump_to must preserve restored offset, got {}",
        scroll_offset_of(&root)
    );
}

#[test]
fn scroll_insets_bottom_growth_keeps_bottom_pinned_scroller_at_end() {
    let mut typesetter = Typesetter::default();
    let viewport = Place {
        x: 0.0,
        y: 0.0,
        width: 240.0,
        height: 200.0,
    };
    let build = |rows: usize, bottom: f32, anchor: bool| -> crate::view::View<()> {
        let items: Vec<crate::view::View<()>> = (0..rows)
            .map(|i| empty::<()>().min_size(240.0, 40.0).key(i))
            .collect();
        let scroller =
            crate::view::scroll(Axis::Down, crate::view::column(items)).scroll_insets(0.0, bottom);
        if anchor {
            scroller.preserve_anchor().into()
        } else {
            scroller.into()
        }
    };

    for anchor in [false, true] {
        let mut gone = Vec::new();
        let mut root = Node::new(build(10, 40.0, anchor));
        root.allocate_root(viewport, &mut typesetter);
        if let Shown::Scroll(scrolled) = &mut root.shown {
            scrolled.offset = scrolled.most;
        }
        root.allocate_root(viewport, &mut typesetter);
        assert!(
            (scroll_offset_of(&root) - 240.0).abs() < 0.5,
            "anchor={anchor}: initial bottom offset should be 240.0, got {}",
            scroll_offset_of(&root)
        );

        // Growing bottom inset from 40 -> 100 increases most from 240 -> 300; stay pinned at end.
        root.update(build(10, 100.0, anchor), &mut gone);
        root.allocate_root(viewport, &mut typesetter);
        assert!(
            (scroll_offset_of(&root) - 300.0).abs() < 0.5,
            "anchor={anchor}: bottom inset growth must keep scroller pinned to new most 300.0, got {}",
            scroll_offset_of(&root)
        );

        // Shrinking bottom inset 100 -> 40 while adding two 40 px rows (length 520, most 320).
        root.update(build(12, 40.0, anchor), &mut gone);
        root.allocate_root(viewport, &mut typesetter);
        assert!(
            (scroll_offset_of(&root) - 320.0).abs() < 0.5,
            "anchor={anchor}: bottom inset change with content growth must stay pinned at 320.0, got {}",
            scroll_offset_of(&root)
        );

        // Adding another row with unchanged bottom inset must not auto-jump to bottom.
        root.update(build(13, 40.0, anchor), &mut gone);
        root.allocate_root(viewport, &mut typesetter);
        assert!(
            (scroll_offset_of(&root) - 320.0).abs() < 0.5,
            "anchor={anchor}: unchanged inset must not auto-scroll on appended content, got {}",
            scroll_offset_of(&root)
        );
    }
}

#[test]
fn scroll_insets_bottom_growth_preserves_scrolled_up_and_short_offsets() {
    let mut typesetter = Typesetter::default();
    let viewport = Place {
        x: 0.0,
        y: 0.0,
        width: 240.0,
        height: 200.0,
    };
    let build = |rows: usize, bottom: f32| -> crate::view::View<()> {
        let items: Vec<crate::view::View<()>> = (0..rows)
            .map(|i| empty::<()>().min_size(240.0, 40.0).key(i))
            .collect();
        crate::view::scroll(Axis::Down, crate::view::column(items))
            .scroll_insets(0.0, bottom)
            .into()
    };

    // Scrolled partway up: growing bottom inset must not snap to bottom.
    let mut gone = Vec::new();
    let mut root = Node::new(build(10, 40.0));
    root.allocate_root(viewport, &mut typesetter);
    if let Shown::Scroll(scrolled) = &mut root.shown {
        scrolled.offset = 80.0;
    }
    root.allocate_root(viewport, &mut typesetter);
    root.update(build(10, 120.0), &mut gone);
    root.allocate_root(viewport, &mut typesetter);
    assert!(
        (scroll_offset_of(&root) - 80.0).abs() < 0.5,
        "scrolled-up view must stay at 80.0 when bottom inset grows, got {}",
        scroll_offset_of(&root)
    );

    // Initially non-overflowing view (120 + 40 = 160 <= 200): growing bottom inset to 120
    // (total 240, most = 40) must keep offset at 0.0 rather than jumping away from top.
    let mut short = Node::new(build(3, 40.0));
    short.allocate_root(viewport, &mut typesetter);
    assert_eq!(scroll_offset_of(&short), 0.0);
    short.update(build(3, 120.0), &mut gone);
    short.allocate_root(viewport, &mut typesetter);
    assert_eq!(
        scroll_offset_of(&short),
        0.0,
        "previously non-overflowing view must remain at top when bottom inset grows"
    );
}

#[test]
fn scroll_insets_bottom_growth_keeps_bottom_pinned_lazy_list_at_end() {
    let mut typesetter = Typesetter::default();
    let viewport = Place {
        x: 0.0,
        y: 0.0,
        width: 240.0,
        height: 200.0,
    };
    let build = |bottom: f32| -> crate::view::View<()> {
        let list = lazy_list(15, 24.0, |at| empty::<()>().min_size(240.0, 40.0).key(at));
        crate::view::scroll(Axis::Down, list)
            .scroll_insets(0.0, bottom)
            .into()
    };

    let mut gone = Vec::new();
    let mut root = Node::new(build(40.0));
    root.allocate_root(viewport, &mut typesetter);
    let initial_most = match &mut root.shown {
        Shown::Scroll(scrolled) => {
            scrolled.offset = scrolled.most;
            scrolled.most
        }
        _ => unreachable!("scroll root"),
    };
    root.allocate_root(viewport, &mut typesetter);
    // Re-pin after bottom rows materialize and converge to their real 40 px height.
    if let Shown::Scroll(scrolled) = &mut root.shown {
        assert!(scrolled.most >= initial_most);
        scrolled.offset = scrolled.most;
    }
    root.allocate_root(viewport, &mut typesetter);
    let pinned_before = match &root.shown {
        Shown::Scroll(scrolled) => {
            assert!((scrolled.offset - scrolled.most).abs() < 0.5);
            scrolled.most
        }
        _ => unreachable!("scroll root"),
    };

    root.update(build(100.0), &mut gone);
    root.allocate_root(viewport, &mut typesetter);
    let (offset_after, most_after) = match &root.shown {
        Shown::Scroll(scrolled) => (scrolled.offset, scrolled.most),
        _ => unreachable!("scroll root"),
    };
    assert!(
        most_after >= pinned_before + 59.5,
        "most must grow by 60 px: before={pinned_before} after={most_after}"
    );
    assert!(
        (offset_after - most_after).abs() < 0.5,
        "bottom-pinned lazy list must stay pinned to converged most={most_after}, got {offset_after}"
    );
}
