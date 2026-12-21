//! Scrolling by wheel, finger and bar, and how a fling glides to rest.

use std::time::{Duration, Instant};

use meridian_canvas::{Curve, NodeId};
use meridian_motion::Spring;

use super::{
    DECELERATION, Frame, Held, Press, RECENT, TURNING, along,
    hit::{find, find_mut, id_of, node_of, scrollable_on, scrolled, scroller},
    latest_span,
};
use crate::{
    tree::{BAR_REST, Glide, Node, Scrolled, Shown},
    view::{Axis, Finger},
};

const FLING_TICK: Duration = Duration::from_millis(16);

pub(super) fn stop_glides<M>(
    node: &mut Node<M>,
    parent: Frame,
    at: (f32, f32),
    now: Instant,
    told: &mut Vec<M>,
) {
    let frame = parent.of(node);
    if !frame.may_hold(node, at) {
        return;
    }
    // Pages turning go on to their page, but for what moves them.
    match &mut node.shown {
        Shown::Scroll(scrolled) if scrolled.paged.is_none() => {
            if let Some(glide) = scrolled.glide {
                let at = glide.at(now);
                if (0.0..=scrolled.most).contains(&at) {
                    scrolled.glide = None;
                    scrolled.offset = at;
                    scrolled.overscroll = 0.0;
                }
            }
        }
        Shown::CodeEditor(editor) => {
            if editor.stop_glide(node.place, now, told) {
                node.sent.subtree_clean = false;
            }
        }
        _ => {}
    }
    let is_scroll = matches!(node.shown, Shown::Scroll(_));
    let scrolled = frame.within(node);
    for (idx, child) in node.children.iter_mut().enumerate() {
        let child_frame = if idx > 0 && is_scroll {
            frame
        } else {
            scrolled
        };
        stop_glides(child, child_frame, at, now, told);
    }
}

pub(super) fn wheel<M>(
    root: &mut Node<M>,
    at: (f32, f32),
    (dx, dy): (f32, f32),
    notches: bool,
    across: bool,
    now: Instant,
    pace: f64,
) -> Option<(NodeId, f32)> {
    let id = if across || dx.abs() > dy.abs() {
        scrollable_on(root, at, Axis::Across)?
    } else {
        scrollable_on(root, at, Axis::Down).or_else(|| scrollable_on(root, at, Axis::Across))?
    };
    let shown = shown_of(root, id);
    let scrolled = scrolled(root, id)?;
    scrolled.bar.until = Some(now + BAR_REST);
    // A wheel turning only up and down scrolls what scrolls across, too.
    let by = if scrolled.axis == Axis::Across && dx != 0.0 {
        dx
    } else {
        dy
    };
    if let Some(paged) = &mut scrolled.paged {
        if !notches {
            paged.held = true;
            scrolled.stop(now);
            scrolled.offset = (scrolled.offset + by).clamp(0.0, scrolled.most);
            return Some((id, scrolled.offset));
        }
        // A wheel turning by less than notches turns once it made one.
        paged.notched += by;
        let turned = paged.notched.trunc();
        paged.notched -= turned;
        if turned != 0.0 {
            let last = (scrolled.most / shown.max(1.0)).round();
            let to = (paged.page as f32 + turned.signum()).clamp(0.0, last);
            paged.page = whole_page(to);
            scrolled.glide_to(to * shown, None, now);
            if let Some(glide) = &mut scrolled.glide {
                glide.pace = pace;
            }
        }
        return None;
    }
    let by = if notches {
        by * shown.powf(2.0 / 3.0)
    } else {
        by
    };
    let (from, carried) = scrolled
        .glide
        .map_or((scrolled.offset, 0.0), |glide| glide.state(now));
    let to = (scrolled.offset + by).clamp(0.0, scrolled.most);
    if notches {
        scrolled.glide = Some(Glide {
            from,
            to,
            velocity: None,
            carried,
            pace,
            curve: Curve::Spring {
                response: Spring::QUICK.response as f32,
            },
            since: now,
            cookie: None,
        });
    } else {
        // A touchpad's own motion is smooth already.
        scrolled.glide = None;
    }
    scrolled.offset = to;
    None
}

fn shown_of<M>(root: &Node<M>, id: NodeId) -> f32 {
    find(root, id, Frame::SURFACE).map_or(0.0, |(node, _)| match &node.shown {
        Shown::Scroll(scrolled) => along(scrolled.axis, (node.place.width, node.place.height)),
        _ => 0.0,
    })
}

fn whole_page(page: f32) -> usize {
    page.max(0.0) as usize
}

pub(super) fn scrolls<M: Clone>(
    root: &mut Node<M>,
    press: &mut Press,
    at: Instant,
    told: &mut Vec<M>,
) -> bool {
    match &mut press.held {
        Held::Scroll {
            scroll,
            axis,
            took,
            offset,
            recent,
            pulled,
        } => {
            drag_scroll(
                root,
                (*scroll, *axis, *took, *offset),
                press.at,
                at,
                recent,
                pulled,
                told,
            );
            true
        }
        Held::CodeScroll {
            editor,
            took,
            offset,
            recent,
        } => {
            drag_code_scroll(root, *editor, (*took, *offset), press.at, at, recent, told);
            true
        }
        &mut Held::Thumb {
            scroll,
            axis,
            took,
            offset,
        } => {
            drag_thumb(root, scroll, axis, press.at, (took, offset), told);
            true
        }
        _ => false,
    }
}

fn overscroll_for(scrolled: &Scrolled, wanted: f32) -> f32 {
    if scrolled.paged.is_some() {
        0.0
    } else if wanted < 0.0 {
        rubber_band(wanted)
    } else if wanted > scrolled.most {
        rubber_band(wanted - scrolled.most)
    } else {
        0.0
    }
}

fn drag_scroll<M: Clone>(
    root: &mut Node<M>,
    (scroll, axis, took, offset): (NodeId, Axis, f32, f32),
    pos: (f32, f32),
    at: Instant,
    recent: &mut Vec<(Instant, f32)>,
    pulled: &mut bool,
    told: &mut Vec<M>,
) {
    let along = along(axis, pos);
    recent.retain(|(when, _)| at.saturating_duration_since(*when) <= RECENT);
    recent.push((at, along));
    let wanted = offset - (along - took);
    let Some(view) = node_of(root, scroll) else {
        return;
    };
    if let Shown::Scroll(scrolled) = &mut view.shown {
        let to = wanted.clamp(0.0, scrolled.most);
        let overscroll = overscroll_for(scrolled, wanted);
        // Drawn where the finger had it a like time before each
        // refresh, which its reports need not come once each.
        scrolled.glide = Some(Glide {
            from: scrolled.offset + scrolled.overscroll,
            to: to + overscroll,
            velocity: None,
            carried: 0.0,
            pace: 1.0,
            curve: Curve::Follow { ago: 0.0 },
            since: at,
            cookie: None,
        });
        scrolled.offset = to;
        scrolled.overscroll = overscroll;
    }
    if let Some((far, pulled_by)) = view.handlers.get().and_then(|h| h.pulled.as_deref())
        && !*pulled
        && -wanted >= *far
    {
        *pulled = true;
        told.push(pulled_by.clone());
    }
}

fn drag_code_scroll<M>(
    root: &mut Node<M>,
    editor: NodeId,
    (took, offset): ((f32, f32), (f32, f32)),
    pos: (f32, f32),
    at: Instant,
    recent: &mut Vec<(Instant, (f32, f32))>,
    told: &mut Vec<M>,
) {
    recent.retain(|(when, _)| at.saturating_duration_since(*when) <= RECENT);
    recent.push((at, pos));
    let Some((view, frame)) = find_mut(root, editor, Frame::SURFACE) else {
        return;
    };
    let place = view.place;
    let scale = frame.scale.max(1e-3);
    let wanted = (
        offset.0 - (pos.0 - took.0) / scale,
        offset.1 - (pos.1 - took.1) / scale,
    );
    if let Shown::CodeEditor(code) = &mut view.shown
        && code.set_scroll_xy(wanted, place, told)
    {
        view.sent.subtree_clean = false;
    }
}

fn drag_thumb<M>(
    root: &mut Node<M>,
    scroll: NodeId,
    axis: Axis,
    at: (f32, f32),
    (took, offset): (f32, f32),
    told: &mut Vec<M>,
) {
    let shown = shown_of(root, scroll);
    let Some((view, frame)) = find_mut(root, scroll, Frame::SURFACE) else {
        return;
    };
    let place = view.place;
    match &mut view.shown {
        Shown::Scroll(scrolled) => {
            let ratio = scrolled.thumb_ratio(shown);
            if ratio > 0.0 {
                let by = (along(axis, at) - took) / ratio;
                scrolled.offset = (offset + by).clamp(0.0, scrolled.most);
            }
        }
        Shown::CodeEditor(editor) => {
            if let Some(track) = editor.scrollbar_track(place, axis) {
                let ratio = track.thumb_ratio() * frame.scale.max(1e-3);
                if ratio > 0.0 {
                    let target = offset + (along(axis, at) - took) / ratio;
                    if editor.set_scroll_along(axis, target, place, told) {
                        view.sent.subtree_clean = false;
                    }
                }
            }
        }
        _ => {}
    }
}

pub(super) fn scroll_with<M>(
    root: &mut Node<M>,
    press: &mut Press,
    at: Instant,
    now: Instant,
) -> bool {
    if matches!(press.by, Finger::Touch(_))
        && let Some(view) = node_of(root, press.target)
        && let place = view.place
        && let Shown::CodeEditor(editor) = &mut view.shown
        && editor.can_touch_scroll(place)
    {
        editor.clear_glides();
        let offset = editor.scroll_offset();
        let took = press.at;
        press.held = Held::CodeScroll {
            editor: press.target,
            took,
            offset,
            recent: vec![(at, took)],
        };
        return true;
    }
    let Some((scroll, axis)) = scroller(root, press.target) else {
        return false;
    };
    let Some(scrolled) = scrolled(root, scroll).filter(|scrolled| dragged_by(scrolled, press.by))
    else {
        return false;
    };
    if let Some(paged) = &mut scrolled.paged {
        paged.held = true;
        scrolled.stop(now);
    }
    let offset = scrolled.offset;
    let took = along(axis, press.at);
    press.held = Held::Scroll {
        scroll,
        axis,
        took,
        offset,
        recent: vec![(at, took)],
        pulled: false,
    };
    true
}

fn dragged_by(scrolled: &Scrolled, finger: Finger) -> bool {
    if scrolled.paged.is_some() {
        scrolled.most > 0.0
    } else {
        matches!(finger, Finger::Touch(_))
    }
}

pub(super) fn speed(recent: &[(Instant, f32)], now: Instant) -> f32 {
    let Some((first_pos, last_pos, took)) = latest_span(recent, now) else {
        return 0.0;
    };
    -(last_pos - first_pos) / took
}

/// Maximum damped displacement when dragging past a scroll view's end.
const OVERSCROLL_LIMIT: f32 = 96.0;

fn rubber_band(over: f32) -> f32 {
    let abs = over.abs();
    let damped = (abs * OVERSCROLL_LIMIT) / (abs + OVERSCROLL_LIMIT * 2.0);
    damped.copysign(over)
}

pub(super) fn fling_code<M>(
    root: &mut Node<M>,
    editor: NodeId,
    velocity: (f32, f32),
    now: Instant,
    pace: f64,
) {
    let Some(view) = node_of(root, editor) else {
        return;
    };
    let bounds = view.place;
    if let Shown::CodeEditor(code) = &mut view.shown {
        code.start_fling(velocity, DECELERATION, bounds, now, pace);
    }
}

pub(super) fn step_code_glides<M>(
    node: &mut Node<M>,
    now: Instant,
    told: &mut Vec<M>,
) -> Option<Instant> {
    if !node.holds.entry {
        return None;
    }
    let mut due = None;
    if let Shown::CodeEditor(editor) = &mut node.shown
        && editor.has_active_glide()
    {
        let (moved, active) = editor.step_glide(node.place, now, told);
        if moved {
            node.sent.subtree_clean = false;
        }
        if active {
            due = Some(now + FLING_TICK);
        }
    }
    node.children
        .iter_mut()
        .filter(|child| child.holds.entry)
        .filter_map(|child| step_code_glides(child, now, told))
        .chain(due)
        .min()
}

pub(super) fn fling<M>(root: &mut Node<M>, scroll: NodeId, speed: f32, now: Instant, pace: f64) {
    let Some(scrolled) = scrolled(root, scroll) else {
        return;
    };
    let was_overscroll = std::mem::take(&mut scrolled.overscroll);
    if was_overscroll != 0.0 {
        scrolled.glide = Some(Glide {
            from: scrolled.offset + was_overscroll,
            to: scrolled.offset,
            velocity: None,
            carried: 0.0,
            pace,
            curve: Curve::Spring {
                response: Spring::SWIFT.response as f32,
            },
            since: now,
            cookie: None,
        });
        return;
    }
    if !pace.is_finite() {
        scrolled.cancel_glide();
        return;
    }
    let to = (scrolled.offset + speed / DECELERATION).clamp(0.0, scrolled.most);
    if to.to_bits() == scrolled.offset.to_bits() {
        return;
    }
    scrolled.glide = Some(Glide {
        from: scrolled.offset,
        to,
        velocity: Some(speed),
        carried: 0.0,
        pace,
        curve: Curve::Decay { rate: DECELERATION },
        since: now,
        cookie: None,
    });
    scrolled.offset = to;
}

pub(super) fn rest<M>(root: &mut Node<M>, id: NodeId, speed: f32, now: Instant, pace: f64) {
    let shown = shown_of(root, id).max(1.0);
    let Some(scrolled) = scrolled(root, id) else {
        return;
    };
    let (at, last) = (scrolled.offset / shown, (scrolled.most / shown).round());
    let Some(paged) = &mut scrolled.paged else {
        return;
    };
    paged.held = false;
    let rested = paged.page as f32;
    let flung = speed / shown;
    let to = if flung >= TURNING {
        at.floor() + 1.0
    } else if flung <= -TURNING {
        at.ceil() - 1.0
    } else {
        at.round()
    };
    let to = to.clamp(rested - 1.0, rested + 1.0).clamp(0.0, last);
    paged.page = whole_page(to);
    scrolled.glide_to(to * shown, Some(speed), now);
    if let Some(glide) = &mut scrolled.glide {
        glide.pace = pace;
    }
}

/// Has the bars in `node` take `now`, `over` the one under the pointer:
/// when the first still showing goes. A scroll view moves of its own
/// accord, so only views laid out holding such a view are looked in.
pub(super) fn rest_bars<M>(
    node: &mut Node<M>,
    over: Option<(NodeId, Axis)>,
    now: Instant,
) -> Option<Instant> {
    let id = id_of(node);
    let mut due = None;
    match &mut node.shown {
        Shown::Scroll(scrolled) => {
            let bar = &mut scrolled.bar;
            let hovered = over.is_some_and(|(oid, _)| Some(oid) == id);
            if bar.hovered && !hovered {
                bar.until = Some(now + BAR_REST);
            }
            bar.hovered = hovered;
            // Shown, it stays until its content has glided where the wheel sent
            // it, and a while after; the glide's end wakes it.
            if scrolled.glide.is_some() && bar.until.is_some() {
                bar.gliding = true;
            } else if std::mem::take(&mut bar.gliding) {
                bar.until = Some(now + BAR_REST);
            }
            if !bar.gliding {
                if bar.until.is_some_and(|until| until <= now) {
                    bar.until = None;
                }
                due = bar.until;
            }
        }
        Shown::CodeEditor(editor) => {
            let v_hovered = id.is_some_and(|own| over == Some((own, Axis::Down)));
            let h_hovered = id.is_some_and(|own| over == Some((own, Axis::Across)));
            if editor.set_bar_hover(v_hovered, h_hovered) {
                node.sent.subtree_clean = false;
            }
        }
        _ => {}
    }
    node.children
        .iter_mut()
        .filter(|child| {
            debug_assert!(
                child.restless || !bar_in(child),
                "a scroll bar shows in a view laid out as settled"
            );
            child.restless
        })
        .filter_map(|child| rest_bars(child, over, now))
        .chain(due)
        .min()
}

fn bar_in<M>(node: &Node<M>) -> bool {
    matches!(&node.shown, Shown::Scroll(scrolled) if scrolled.bar.until.is_some()
        || scrolled.bar.hovered
        || scrolled.bar.held
        || scrolled.bar.gliding)
        || node.children.iter().any(bar_in)
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use meridian_canvas::Curve;
    use meridian_motion::Spring;

    use super::speed;
    use crate::tree::Glide;

    #[test]
    fn fling_speed_uses_latest_window_and_drops_after_pause() {
        let start = Instant::now();
        // Slow drag for 60 ms followed by a fast 30 ms flick upward (-30 px in 30 ms = 1000 px/s).
        let recent = [
            (start, 200.0),
            (start + Duration::from_millis(60), 194.0),
            (start + Duration::from_millis(75), 179.0),
            (start + Duration::from_millis(90), 164.0),
        ];
        let lift = start + Duration::from_millis(95);
        let fast = speed(&recent, lift);
        assert!(
            (fast - 1000.0).abs() < 1.0,
            "expected ~1000 px/s from last 30 ms, got {fast}"
        );
        // Pausing > 42 ms before lifting yields zero fling speed.
        assert!(speed(&recent, start + Duration::from_millis(145)).abs() < 1e-6);
    }

    #[test]
    fn glide_state_tracks_pace_and_carries_running_velocity() {
        let now = Instant::now();
        let fast = Glide {
            from: 0.0,
            to: 200.0,
            velocity: None,
            carried: 0.0,
            pace: 2.0,
            curve: Curve::Spring {
                response: Spring::QUICK.response as f32,
            },
            since: now,
            cookie: None,
        };
        let normal = Glide { pace: 1.0, ..fast };
        let t = now + Duration::from_millis(50);
        let (fast_at, fast_vel) = fast.state(t);
        let (normal_at, _) = normal.state(t);
        assert!(
            fast_at > normal_at + 10.0,
            "higher pace should advance further: fast={fast_at}, normal={normal_at}"
        );
        assert!(
            fast_vel > 100.0,
            "mid-spring should have positive velocity: {fast_vel}"
        );

        // Interrupting with carried velocity keeps moving faster than starting from rest.
        let chained = Glide {
            from: fast_at,
            to: 400.0,
            velocity: None,
            carried: fast_vel,
            pace: 2.0,
            curve: fast.curve,
            since: t,
            cookie: None,
        };
        let zero_vel = Glide {
            carried: 0.0,
            ..chained
        };
        let t2 = t + Duration::from_millis(20);
        assert!(
            chained.at(t2) > zero_vel.at(t2) + 5.0,
            "carried velocity should avoid mid-wheel stall: chained={}, zero={}",
            chained.at(t2),
            zero_vel.at(t2)
        );
    }
}
