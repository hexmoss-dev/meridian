use meridian_canvas::{Edit, NodeId, Point};
use meridian_motion::Spring;

use super::super::{Drawing, Fade, FoldBounds, ParentFade, animate::AttachedSet, look::cuts};
use super::transitions::{
    Folds, child_sticky_top, departing_fade, entering_fade, max_fade_response, place_departing_id,
    scroll_content_bounds, stack_transitions,
};
use crate::{
    tree::{Node, Shown},
    view::FadePose,
};

struct ChildrenPass<'a> {
    drawn: bool,
    is_stack: bool,
    room: f32,
    cut_spring: Option<Spring>,
    stack_in: Option<(Spring, FadePose)>,
    stack_out: Option<(Spring, FadePose)>,
    parent_fade: Option<ParentFade>,
    folds: &'a Folds,
}

impl Drawing<'_> {
    #[expect(
        clippy::too_many_arguments,
        reason = "internal traversal helper passing cut, fold, and sticky offset"
    )]
    pub(super) fn inside<M>(
        &mut self,
        node: &mut Node<M>,
        drawn: bool,
        parent_fade: Option<ParentFade>,
        children_out: Option<&mut Option<u32>>,
        mut cut: Vec<NodeId>,
        fold_bounds: Option<FoldBounds>,
        sticky_top: f32,
        children: &mut Vec<NodeId>,
    ) {
        let folds = Folds::of(node, drawn);
        let glided = self.scroll(node);
        sync_carousel_page_poses(node);
        if cuts(node) {
            let own = cut.len();
            self.children(
                node,
                drawn,
                parent_fade,
                children_out,
                &folds,
                sticky_top,
                &mut cut,
            );
            let is_scroll = matches!(node.shown, Shown::Scroll(_));
            let content_count = usize::from(node.children.first().is_some_and(|c| c.sent.listed));
            let mut pinned_ids = if is_scroll && cut.len() > own + content_count {
                cut.split_off(own + content_count)
            } else {
                Vec::new()
            };
            self.departing(
                node,
                own,
                &folds,
                &mut cut,
                is_scroll.then_some(&mut pinned_ids),
            );
            if !is_scroll && cut.is_empty() {
                if let Some((id, _)) = node.sent.cut.take() {
                    node.sent.cut_children.clear();
                    self.destroy(id);
                }
            } else {
                // What its own group held goes into the cut one: a node is in
                // one group at a time.
                if node.sent.cut.is_none()
                    && !node.sent.children.is_empty()
                    && let Some((group, _)) = node.sent.group
                {
                    self.edits.push(Edit::Children {
                        group,
                        children: Vec::new(),
                    });
                    node.sent.children.clear();
                }
                children.push(self.cut(node, cut, fold_bounds));
            }
            children.extend(pinned_ids);
            self.bar(node, glided, children);
        } else {
            if let Some((id, _)) = node.sent.cut.take() {
                node.sent.cut_children.clear();
                self.destroy(id);
            }
            let own = children.len();
            self.children(
                node,
                drawn,
                parent_fade,
                children_out,
                &folds,
                sticky_top,
                children,
            );
            self.departing(node, own, &folds, children, None);
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "internal traversal helper passing fold and sticky offset"
    )]
    fn children<M>(
        &mut self,
        node: &mut Node<M>,
        drawn: bool,
        parent_fade: Option<ParentFade>,
        mut children_out: Option<&mut Option<u32>>,
        folds: &Folds,
        sticky_top: f32,
        ids: &mut Vec<NodeId>,
    ) {
        let transitions = stack_transitions(node, self.mode.pace);
        // A scroll view's content is cut to its room, which glides as the
        // view does, for what folds or glides in it not to be cut short.
        let cut_spring = node
            .look
            .spring
            .or(self.transition)
            .filter(|_| matches!(node.shown, Shown::Scroll(_)));
        let pass = ChildrenPass {
            drawn,
            is_stack: matches!(node.shown, Shown::Stack { .. }),
            room: node.place.height,
            cut_spring,
            stack_in: transitions.enter,
            stack_out: transitions.leave,
            parent_fade,
            folds,
        };
        let Node {
            shown,
            place,
            children,
            sent,
            ..
        } = node;
        let slowest_fade_child = if children_out
            .as_ref()
            .is_some_and(|pending| pending.is_some())
        {
            children
                .iter()
                .enumerate()
                .filter(|(_, child)| shown.shows(child))
                .filter_map(|(index, child)| max_fade_response(child).map(|resp| (index, resp)))
                .max_by(|(a_idx, a_resp), (b_idx, b_resp)| {
                    a_resp.total_cmp(b_resp).then_with(|| b_idx.cmp(a_idx))
                })
                .map(|(index, _)| index)
        } else {
            None
        };
        let attached_ids = AttachedSet::of(&sent.children, &sent.cut_children);
        for (index, child) in children.iter_mut().enumerate() {
            child.cut_spring = if index == 0 { pass.cut_spring } else { None };
            child.scroll_bounds = match shown {
                Shown::Scroll(scrolled) if index == 0 => {
                    Some(scroll_content_bounds(scrolled, *place, child))
                }
                _ => None,
            };
            let child_sticky = child_sticky_top(shown, index, sticky_top);
            // A sticky view goes down no further than the bottom of what
            // it is in.
            child.stuck = child.look.sticky.then_some(meridian_canvas::Sticky {
                top: sticky_top,
                until: pass.room - child.place.height,
            });
            let attached = child
                .sent
                .group
                .as_ref()
                .is_some_and(|&(id, _)| attached_ids.contains(id));
            child.sent.listed = false;
            if shown.shows(child) {
                let takes_cookie = slowest_fade_child.is_none_or(|slowest| slowest == index);
                self.draw_shown_child(
                    child,
                    attached,
                    &pass,
                    child_sticky,
                    children_out.as_deref_mut(),
                    takes_cookie,
                    ids,
                );
            } else {
                self.draw_hidden_child(child, attached, pass.stack_out, ids);
            }
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "internal traversal helper carrying parent fade and settle-cookie ownership"
    )]
    fn draw_shown_child<M>(
        &mut self,
        child: &mut Node<M>,
        attached: bool,
        pass: &ChildrenPass<'_>,
        sticky_top: f32,
        children_out: Option<&mut Option<u32>>,
        takes_cookie: bool,
        ids: &mut Vec<NodeId>,
    ) {
        if child.sent.group.is_none() && !self.ids.fit() {
            child.sent.budget_skipped = true;
            child.sent.subtree_undrawn_focusable = false;
            return;
        }
        child.sent.budget_skipped = false;
        if let Some(pending) = children_out
            && let Some(cf) = child.look.fade
        {
            let cookie = if takes_cookie {
                pending.unwrap_or(0)
            } else {
                0
            };
            let fade = if cf.children_only {
                Fade::ChildrenOut(cookie)
            } else {
                Fade::Out(cf.spring, cookie, cf.pose())
            };
            child.leaving = None;
            let (id, faded) = self.node_in(child, Some(fade), sticky_top);
            if takes_cookie && faded {
                *pending = None;
            }
            ids.push(id);
            child.sent.listed = true;
            return;
        }
        // Only a stack drawn before crossfades, and only a view
        // drawn before has what folds come into it: what first
        // shows is there at once.
        let fade = if self.mode.snap_layout && self.transition.is_none() {
            None
        } else {
            entering_fade(
                child,
                pass.drawn,
                attached,
                pass.is_stack,
                pass.stack_in,
                pass.parent_fade,
                pass.folds,
            )
        };
        child.leaving = None;
        ids.push(self.node_in(child, fade, sticky_top).0);
        child.sent.listed = true;
    }

    fn draw_hidden_child<M>(
        &mut self,
        child: &mut Node<M>,
        attached: bool,
        stack_out: Option<(Spring, FadePose)>,
        ids: &mut Vec<NodeId>,
    ) {
        if self.allows_leaving()
            && attached
            && let Some(spring) = child.look.folds.then_some(child.look.spring).flatten()
        {
            self.leave_child(
                child,
                |cookie| Fade::Fold(spring, cookie, Point::default()),
                ids,
            );
        } else if self.allows_leaving()
            && let Some((spring, leave_pose)) = stack_out.filter(|_| attached)
        {
            self.leave_child(child, |cookie| Fade::Out(spring, cookie, leave_pose), ids);
        } else {
            child.sent.budget_skipped = false;
            child.leaving = None;
            child.sent.attention_cookie = None;
            if let Some((id, _)) = child.sent.attention_node.take() {
                if let Some((group, _)) = child.sent.group
                    && child.sent.children.contains(&id)
                {
                    child.sent.children.retain(|&cid| cid != id);
                    self.edits.push(Edit::Children {
                        group,
                        children: child.sent.children.clone(),
                    });
                }
                self.destroy(id);
            }
        }
    }

    fn leave_child<M>(
        &mut self,
        child: &mut Node<M>,
        fade: impl FnOnce(u32) -> Fade,
        ids: &mut Vec<NodeId>,
    ) {
        let starting = child.leaving.is_none();
        let cookie = *child.leaving.get_or_insert_with(|| self.ids.cookie());
        let (id, faded) = self.node(child, Some(fade(cookie)));
        if starting && !faded {
            child.leaving = None;
        } else {
            ids.push(id);
            child.sent.listed = true;
        }
    }

    fn departing<M>(
        &mut self,
        node: &mut Node<M>,
        own: usize,
        folds: &Folds,
        ids: &mut Vec<NodeId>,
        mut outside: Option<&mut Vec<NodeId>>,
    ) {
        let mut at = 0;
        while at < node.departing.len() {
            let departing = &mut node.departing[at];
            let goes_outside = outside.is_some() && departing.at > 0;
            if departing.slide_out {
                if departing.cookie.is_none() {
                    let gone = node.departing.remove(at);
                    self.forget(gone.node);
                    continue;
                }
                let (id, _) = self.node(&mut departing.node, None);
                place_departing_id(
                    id,
                    own + departing.at,
                    goes_outside,
                    outside.as_deref_mut(),
                    ids,
                );
                at += 1;
                continue;
            }
            let starting = departing.cookie.is_none();
            if starting {
                departing.shift = folds.folding_to(departing.node.place.y);
            }
            let cookie = *departing.cookie.get_or_insert_with(|| self.ids.cookie());
            let fade = departing_fade(departing, cookie);
            let (id, faded) = self.node(&mut departing.node, Some(fade));
            if starting && !faded {
                let gone = node.departing.remove(at);
                self.forget(gone.node);
                continue;
            }
            place_departing_id(
                id,
                own + departing.at,
                goes_outside,
                outside.as_deref_mut(),
                ids,
            );
            at += 1;
        }
    }
}

fn sync_carousel_page_poses<M>(node: &mut Node<M>) {
    let Shown::Scroll(scrolled) = &node.shown else {
        return;
    };
    let Some(paged) = scrolled.paged else {
        return;
    };
    let shown = match scrolled.axis {
        crate::view::Axis::Across => node.place.width,
        crate::view::Axis::Down => node.place.height,
    }
    .max(1.0);
    let offset_pages = scrolled.offset / shown;
    let Some(content) = node.children.first_mut() else {
        return;
    };
    let mut changed = false;
    for (idx, page) in content.children.iter_mut().enumerate() {
        let weight = (offset_pages - idx as f32).abs().clamp(0.0, 1.0);
        let instant = paged.held;
        if page.spatial_pose_weight.to_bits() != weight.to_bits() || page.pose_instant != instant {
            page.spatial_pose_weight = weight;
            page.pose_instant = instant;
            page.sent.subtree_clean = false;
            changed = true;
        }
    }
    if changed {
        content.sent.subtree_clean = false;
    }
}
