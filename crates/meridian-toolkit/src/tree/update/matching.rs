//! Child node matching by key, call-site, and position during reconciliation.

use std::{
    collections::{HashMap, VecDeque, hash_map::Entry},
    panic::Location,
};

use crate::{
    tree::Node,
    view::{Kind, View},
};

pub(super) fn sort<M>(kind: &Kind<M>) -> u8 {
    match kind {
        Kind::Boxed(_) => 0,
        // A kept view is kept as the overlay of what it makes, as a view
        // made in the style shows.
        Kind::Overlay(_) | Kind::Kept(_) | Kind::Styled(_) => 1,
        Kind::Label(_) => 2,
        Kind::Empty => 3,
        Kind::Grid(_) => 4,
        Kind::Stack(_) => 5,
        Kind::Icon(_) => 6,
        Kind::Scroll(..) => 7,
        Kind::LazyGrid(_) => 8,
        Kind::Entry(_) => 9,
        Kind::Picture(_) => 10,
        Kind::Spinner => 11,
        Kind::Path(_) => 12,
        Kind::Marquee(..) => 13,
        Kind::Centred(_) => 14,
        Kind::Columns(_) => 15,
        Kind::Form(..) => 16,
        Kind::Wrap(_) => 17,
        Kind::LazyList(_) => 18,
        Kind::Levels(_) => 19,
        Kind::CodeEditor(_) => 20,
        Kind::RichText(_) => 21,
        Kind::SidePanel(_) => 22,
    }
}

pub(super) fn same_site(a: &Location<'static>, b: &Location<'static>) -> bool {
    std::ptr::eq(a, b) || a.line() == b.line() && a.column() == b.column() && a.file() == b.file()
}

#[cfg(debug_assertions)]
pub(super) fn warn_duplicate_sibling_keys<M>(views: &[View<M>]) {
    if views.len() < 2 {
        return;
    }
    if views.len() <= 16 {
        for (at, view) in views.iter().enumerate() {
            let Some(key) = view.key else {
                continue;
            };
            if views[at + 1..].iter().any(|other| other.key == Some(key)) {
                tracing::warn!(
                    "duplicate sibling key {key:?} at {} (sibling keys must be unique)",
                    view.site
                );
                return;
            }
        }
        return;
    }
    let mut seen = std::collections::HashSet::with_capacity(views.len());
    for view in views {
        if let Some(key) = view.key
            && !seen.insert(key)
        {
            tracing::warn!(
                "duplicate sibling key {key:?} at {} (sibling keys must be unique)",
                view.site
            );
            return;
        }
    }
}

enum MatchSlot {
    One(usize),
    Many(VecDeque<usize>),
}

impl MatchSlot {
    fn push(&mut self, at: usize) {
        match self {
            Self::One(first) => {
                let mut queue = VecDeque::with_capacity(2);
                queue.push_back(*first);
                queue.push_back(at);
                *self = Self::Many(queue);
            }
            Self::Many(queue) => queue.push_back(at),
        }
    }
}

enum Claimed {
    Small(u64),
    Large(Vec<bool>),
}

impl Claimed {
    fn new(len: usize) -> Self {
        if len <= u64::BITS as usize {
            Self::Small(0)
        } else {
            Self::Large(vec![false; len])
        }
    }

    fn is_free(&self, at: usize) -> bool {
        match self {
            Self::Small(bits) => (*bits & (1_u64 << at)) == 0,
            Self::Large(flags) => !flags[at],
        }
    }

    fn claim(&mut self, at: usize) {
        match self {
            Self::Small(bits) => *bits |= 1_u64 << at,
            Self::Large(flags) => flags[at] = true,
        }
    }
}

type MadeSlots = Vec<(&'static Location<'static>, u8, MatchSlot)>;
type KeyedSlots = HashMap<(crate::view::Key, u8), MatchSlot>;

fn index_nodes<M>(nodes: &[Node<M>], use_key_map: bool) -> (MadeSlots, KeyedSlots) {
    let mut made: MadeSlots = Vec::new();
    let mut keyed: KeyedSlots = HashMap::new();
    for (at, node) in nodes.iter().enumerate() {
        let node_sort = node.sort();
        if let Some(key) = node.key {
            if use_key_map {
                if keyed.is_empty() {
                    keyed.reserve(nodes.len() - at);
                }
                match keyed.entry((key, node_sort)) {
                    Entry::Vacant(entry) => {
                        entry.insert(MatchSlot::One(at));
                    }
                    Entry::Occupied(mut entry) => entry.get_mut().push(at),
                }
            }
            continue;
        }
        match made
            .iter_mut()
            .find(|(site, made_sort, _)| *made_sort == node_sort && same_site(site, node.site))
        {
            Some((_, _, slot)) => slot.push(at),
            None => made.push((node.site, node_sort, MatchSlot::One(at))),
        }
    }
    (made, keyed)
}

fn pop_keyed(keyed: &mut KeyedSlots, key: crate::view::Key, view_sort: u8) -> Option<usize> {
    match keyed.entry((key, view_sort)) {
        Entry::Vacant(_) => None,
        Entry::Occupied(mut entry) => match entry.get_mut() {
            MatchSlot::One(at) => {
                let at = *at;
                entry.remove();
                Some(at)
            }
            MatchSlot::Many(queue) => {
                let at = queue.pop_front();
                if queue.is_empty() {
                    entry.remove();
                }
                at
            }
        },
    }
}

fn pop_made(
    made: &mut MadeSlots,
    site: &'static Location<'static>,
    view_sort: u8,
) -> Option<usize> {
    let pos = made.iter().position(|(made_site, made_sort, _)| {
        *made_sort == view_sort && same_site(made_site, site)
    })?;
    match &mut made[pos].2 {
        MatchSlot::One(at) => {
            let at = *at;
            made.swap_remove(pos);
            Some(at)
        }
        MatchSlot::Many(queue) => {
            let at = queue.pop_front();
            if queue.is_empty() {
                made.swap_remove(pos);
            }
            at
        }
    }
}

/// Which of `nodes` each of `views` takes on, if any: the one of its kind
/// with its key; without a key, the next of its kind made where it was
/// made, so a sibling coming or going before it moves nothing onto it;
/// else, for a view made somewhere new, the one in its place, as one
/// branch of an `if` changes into the other.
pub(super) fn matched<M>(nodes: &[Node<M>], views: &[View<M>]) -> Vec<Option<usize>> {
    if views.is_empty() {
        return Vec::new();
    }
    if nodes.is_empty() {
        return vec![None; views.len()];
    }
    if let ([node], [view]) = (nodes, views) {
        let same = node.key == view.key && node.sort() == sort(&view.kind);
        return vec![same.then_some(0)];
    }

    let mut claimed = Claimed::new(nodes.len());
    let use_key_map = nodes.len() > 16;
    let (mut made, mut keyed) = index_nodes(nodes, use_key_map);
    let mut found: Vec<Option<usize>> = views
        .iter()
        .map(|view| {
            let view_sort = sort(&view.kind);
            let matched_at = match view.key {
                Some(key) if use_key_map => pop_keyed(&mut keyed, key, view_sort),
                Some(key) => (0..nodes.len()).find(|&at| {
                    claimed.is_free(at)
                        && nodes[at].key == Some(key)
                        && nodes[at].sort() == view_sort
                }),
                None => pop_made(&mut made, view.site, view_sort),
            };
            if let Some(at) = matched_at {
                claimed.claim(at);
            }
            matched_at
        })
        .collect();
    for (at, (view, node)) in views.iter().zip(nodes).enumerate() {
        if found[at].is_some() || view.key.is_some() || !claimed.is_free(at) {
            continue;
        }
        if node.key.is_none() && node.sort() == sort(&view.kind) {
            found[at] = Some(at);
            claimed.claim(at);
        }
    }
    found
}
