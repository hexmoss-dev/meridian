use super::*;

fn icon() -> Piece {
    Piece {
        width: 56.0,
        height: 60.0,
        fixed: false,
        room: 1.0,
        gap: 0.0,
        after: 0.0,
        lane: Lane::Center,
    }
}

fn across(width: f32) -> Span {
    Span {
        start: 0.0,
        end: width,
        whole: false,
    }
}

fn sizing() -> Sizing {
    Sizing {
        icon: 48.0,
        image: 48.0,
        fit: 1.0,
        grown: 1.0,
        pointer: None,
        bounce: 20.0,
        trailing: 0.0,
    }
}

#[test]
fn icons_go_side_by_side_in_the_middle_of_the_row() {
    let laid = lay_out(&[icon(), icon()], &sizing(), across(400.0));
    assert!((laid.rest_width - 114.0).abs() < 1e-3);
    let xs: Vec<f32> = laid.slots.iter().map(|slot| slot.x).collect();
    assert_eq!(xs, [143.0, 201.0]);
    assert!((laid.headroom - 20.0).abs() < 1e-3);
}

#[test]
fn the_icon_under_the_pointer_grows_whole_and_its_middle_stays_under_it() {
    let sizing = Sizing {
        image: 96.0,
        pointer: Some(300.0),
        ..sizing()
    };
    let big = Piece {
        width: 112.0,
        height: 120.0,
        ..icon()
    };
    let laid = lay_out(&[big, big, big], &sizing, across(600.0));
    let middle = laid.slots[1];
    assert!((middle.scale - 1.0).abs() < 1e-3, "{middle:?}");
    assert!((middle.x + 56.0 - 300.0).abs() < 1e-3, "{middle:?}");
    assert!(laid.slots[0].scale > 0.5 && laid.slots[0].scale < 1.0);
}

#[test]
fn a_gap_opens_an_icon_wide_before_the_piece_it_is_before() {
    let mut second = icon();
    second.gap = 1.0;
    let laid = lay_out(&[icon(), second], &sizing(), across(400.0));
    assert!((laid.slots[1].x - laid.slots[0].x - 2.0 * 58.0).abs() < 1e-3);
}

#[test]
fn along_the_whole_span_each_lane_goes_to_its_part() {
    let lane = |lane| Piece { lane, ..icon() };
    let pieces = [
        lane(Lane::Start),
        lane(Lane::Center),
        lane(Lane::End),
        lane(Lane::End),
    ];
    let span = Span {
        start: 10.0,
        end: 610.0,
        whole: true,
    };
    let laid = lay_out(&pieces, &sizing(), span);
    let xs: Vec<f32> = laid.slots.iter().map(|slot| slot.x).collect();
    assert_eq!(xs, [10.0, 282.0, 496.0, 554.0]);
    // Run together, as without the whole span.
    let together = lay_out(
        &pieces,
        &sizing(),
        Span {
            whole: false,
            ..span
        },
    );
    assert!((together.slots[1].x - together.slots[0].x - 58.0).abs() < 1e-3);
}

#[test]
fn a_middle_lane_too_long_for_the_middle_keeps_clear_of_the_start() {
    let lane = |lane| Piece { lane, ..icon() };
    let mut pieces = vec![lane(Lane::Start); 4];
    pieces.push(lane(Lane::Center));
    let span = Span {
        start: 0.0,
        end: 400.0,
        whole: true,
    };
    let laid = lay_out(&pieces, &sizing(), span);
    // The start's four end at 230; the middle's one comes after them.
    assert!(
        (laid.slots[4].x - 232.0).abs() < 1e-3,
        "{:?}",
        laid.slots[4]
    );
}

#[test]
fn a_row_too_wide_shrinks_as_far_as_it_needs_to_fit() {
    let pieces = [icon(); 10];
    let (fit, grown) = fit_into(&pieces, &sizing(), 300.0);
    assert!(fit < 1.0);
    assert!((grown - fit).abs() < f32::EPSILON, "nothing grows");
    let fitted = Sizing {
        fit,
        grown,
        ..sizing()
    };
    assert!(wanted_width(&pieces, &fitted) <= 300.0);
    let wider = fit + 0.01;
    assert!(
        wanted_width(
            &pieces,
            &Sizing {
                fit: wider,
                grown: wider,
                ..sizing()
            }
        ) > 300.0
    );
    assert_eq!(fit_into(&[icon()], &sizing(), 300.0), (1.0, 1.0));
}

#[test]
fn icons_growing_in_a_row_short_of_room_shrink_it_half_as_far_and_grow_less() {
    let big = Piece {
        width: 112.0,
        height: 120.0,
        ..icon()
    };
    let pieces = [big; 10];
    let magnifying = Sizing {
        image: 96.0,
        ..sizing()
    };
    let width = 400.0;
    let fits = |fit: f32, grown: f32| {
        wanted_width(
            &pieces,
            &Sizing {
                fit,
                grown,
                ..magnifying
            },
        ) <= width
    };
    let at_rest = |fit: f32| fit / 2.0;
    let whole = largest(|fit| fits(fit, fit));
    let bare = largest(|fit| fits(fit, at_rest(fit)));
    let (fit, grown) = fit_into(&pieces, &magnifying, width);
    assert!(
        (fit - f32::midpoint(whole, bare)).abs() < 1e-3,
        "{fit} between {whole} and {bare}"
    );
    assert!(grown > at_rest(fit) && grown < fit, "{grown} for {fit}");
    assert!(fits(fit, grown));
    assert!(!fits(fit, grown + 0.01), "it grows as far as there is room");
}

#[test]
fn magnification_is_continuous_across_icon_boundaries_and_subpixel_steps() {
    let big = Piece {
        width: 112.0,
        height: 120.0,
        ..icon()
    };
    let pieces = [big, big, big, big];
    let base = Sizing {
        image: 96.0,
        ..sizing()
    };
    let span = across(600.0);
    let at_rest = lay_out(&pieces, &base, span);
    let start = at_rest.slots[0].x;
    let end = at_rest.slots[3].x + big.width * base.rest();

    let mut prev = lay_out(
        &pieces,
        &Sizing {
            pointer: Some(start),
            ..base
        },
        span,
    );
    let mut subpixel_changes = 0usize;
    let step = 0.25_f32;
    let mut x = start + step;
    while x <= end {
        let next = lay_out(
            &pieces,
            &Sizing {
                pointer: Some(x),
                ..base
            },
            span,
        );
        let mut moved_any = false;
        for (index, (was, now)) in prev.slots.iter().zip(&next.slots).enumerate() {
            let dx = (now.x - was.x).abs();
            let dscale = (now.scale - was.scale).abs();
            if dx > 1e-4 || dscale > 1e-5 {
                moved_any = true;
            }
            assert!(
                dx < 0.75,
                "slot {index} jumped by {dx:.3} px at pointer={x:.2} (from {:.3} to {:.3})",
                was.x,
                now.x
            );
            assert!(
                dscale < 0.02,
                "slot {index} scale jumped by {dscale:.4} at pointer={x:.2}"
            );
        }
        if moved_any {
            subpixel_changes += 1;
        }
        prev = next;
        x += step;
    }
    assert!(
        subpixel_changes > 500,
        "expected continuous sub-pixel updates, got {subpixel_changes}"
    );
}

#[test]
fn magnification_ramps_smoothly_across_whole_edge_lane_boundaries() {
    let big = Piece {
        width: 112.0,
        height: 120.0,
        lane: Lane::Center,
        ..icon()
    };
    let pieces = [big, big, big];
    let base = Sizing {
        image: 96.0,
        ..sizing()
    };
    let span = Span {
        start: 0.0,
        end: 800.0,
        whole: true,
    };
    let at_rest = lay_out(&pieces, &base, span);
    let lane_left = at_rest.slots[0].x;

    let mut prev = lay_out(
        &pieces,
        &Sizing {
            pointer: Some(lane_left - 200.0),
            ..base
        },
        span,
    );
    let mut x = lane_left - 199.0;
    while x <= lane_left + 10.0 {
        let next = lay_out(
            &pieces,
            &Sizing {
                pointer: Some(x),
                ..base
            },
            span,
        );
        for (index, (was, now)) in prev.slots.iter().zip(&next.slots).enumerate() {
            let dscale = (now.scale - was.scale).abs();
            assert!(
                dscale < 0.03,
                "slot {index} scale popped by {dscale:.4} entering lane at pointer={x:.1}"
            );
        }
        prev = next;
        x += 1.0;
    }
}

#[test]
fn trailing_piece_after_gap_expands_only_its_own_lane() {
    let mut center = icon();
    center.lane = Lane::Center;
    let mut end_trash = icon();
    end_trash.lane = Lane::End;
    let span = Span {
        start: 0.0,
        end: 800.0,
        whole: true,
    };
    let without = lay_out(&[center, center, end_trash], &sizing(), span);
    let mut with_after = center;
    with_after.after = 1.0;
    let with = lay_out(&[center, with_after, end_trash], &sizing(), span);
    assert!(
        (with.slots[2].x - without.slots[2].x).abs() < 1e-3,
        "trailing gap after apps must not move Lane::End trash"
    );
    assert!(
        with.slots[0].x < without.slots[0].x,
        "trailing gap after apps must recenter Lane::Center around expanded width"
    );
    assert!(
        (with.slots[1].after - 58.0).abs() < 1e-3,
        "slot.after must carry full gap width"
    );
}

#[test]
fn wanted_width_matches_laid_and_pointer_in_reach_skips_empty_bar_gaps() {
    let big = Piece {
        width: 112.0,
        height: 120.0,
        ..icon()
    };
    let pieces = [
        Piece {
            lane: Lane::Start,
            ..big
        },
        Piece {
            lane: Lane::Center,
            ..big
        },
        Piece {
            lane: Lane::Center,
            ..big
        },
        Piece {
            lane: Lane::End,
            ..big
        },
    ];
    let base = Sizing {
        image: 96.0,
        trailing: 0.5,
        ..sizing()
    };
    let centered = lay_out(&pieces, &base, across(1920.0));
    assert!((wanted_width(&pieces, &base) - wanted_width_of(&centered, &base)).abs() < 1e-3);

    let whole = Span {
        start: 12.0,
        end: 1908.0,
        whole: true,
    };
    let resting = lay_out(&pieces, &base, whole);
    // Empty gap between Start (~12..68) and Center (~900..1016): pointer at 500 is out of reach.
    assert!(!pointer_in_reach(&pieces, &base, whole, 500.0));
    let in_gap = lay_out(
        &pieces,
        &Sizing {
            pointer: Some(500.0),
            ..base
        },
        whole,
    );
    assert_eq!(in_gap.slots, resting.slots);

    // Pointer over Center lane is within reach and magnifies icons.
    assert!(pointer_in_reach(&pieces, &base, whole, 960.0));
    let over_center = lay_out(
        &pieces,
        &Sizing {
            pointer: Some(960.0),
            ..base
        },
        whole,
    );
    assert!(over_center.slots[1].scale > base.rest());

    // More than 3 interleaved runs spill cleanly from inline storage to heap.
    let interleaved = [
        Piece {
            lane: Lane::Start,
            ..big
        },
        Piece {
            lane: Lane::Center,
            ..big
        },
        Piece {
            lane: Lane::Start,
            ..big
        },
        Piece {
            lane: Lane::End,
            ..big
        },
    ];
    let spilled = lay_out(&interleaved, &base, whole);
    assert_eq!(spilled.slots.len(), 4);
}
