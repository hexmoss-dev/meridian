//! Child node matching by key, call-site, and position during reconciliation.

use std::{
    collections::{HashMap, VecDeque},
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

/// Which of `nodes` each of `views` takes on, if any: the one of its kind
/// with its key; without a key, the next of its kind made where it was
/// made, so a sibling coming or going before it moves nothing onto it;
/// else, for a view made somewhere new, the one in its place, as one
/// branch of an `if` changes into the other.
pub(super) fn matched<M>(nodes: &[Node<M>], views: &[View<M>]) -> Vec<Option<usize>> {
    let mut claimed = vec![false; nodes.len()];
    let mut made: Vec<(&'static Location<'static>, u8, VecDeque<usize>)> = Vec::new();
    let use_key_map = nodes.len() > 16;
    let mut keyed: HashMap<(crate::view::Key, u8), VecDeque<usize>> = if use_key_map {
        HashMap::with_capacity(nodes.len())
    } else {
        HashMap::new()
    };
    for (at, node) in nodes.iter().enumerate() {
        let sort = node.sort();
        if let Some(key) = node.key {
            if use_key_map {
                keyed.entry((key, sort)).or_default().push_back(at);
            }
            continue;
        }
        match made
            .iter_mut()
            .find(|(site, made, _)| *made == sort && same_site(site, node.site))
        {
            Some((_, _, ats)) => ats.push_back(at),
            None => made.push((node.site, sort, VecDeque::from([at]))),
        }
    }
    let mut found: Vec<Option<usize>> = views
        .iter()
        .map(|view| {
            let sort = sort(&view.kind);
            let found = match view.key {
                Some(key) if use_key_map => {
                    keyed.get_mut(&(key, sort)).and_then(VecDeque::pop_front)
                }
                Some(key) => (0..nodes.len()).find(|&at| {
                    !claimed[at] && nodes[at].key == Some(key) && nodes[at].sort() == sort
                }),
                None => made
                    .iter_mut()
                    .find(|(site, made, _)| *made == sort && same_site(site, view.site))
                    .and_then(|(_, _, ats)| ats.pop_front()),
            };
            if let Some(at) = found {
                claimed[at] = true;
            }
            found
        })
        .collect();
    for (at, view) in views.iter().enumerate() {
        if found[at].is_some() || view.key.is_some() || claimed.get(at) != Some(&false) {
            continue;
        }
        if nodes[at].key.is_none() && nodes[at].sort() == sort(&view.kind) {
            found[at] = Some(at);
            claimed[at] = true;
        }
    }
    found
}
