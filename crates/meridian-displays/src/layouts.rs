//! How each set of displays was kept: one layout for every set plugged in
//! together, gone back to whenever that set is plugged in again. Kept in
//! the displays settings.

pub use meridian_config::groups::{DisplayIdentity as Identity, KeptDisplay as Kept};
use meridian_config::{Store, groups::Displays};

/// How the displays of one set were kept.
pub type Layout = Vec<Kept>;

/// Matches each connected display to a distinct entry in `layout`, preferring
/// exact connector matches before pairing remaining look-alikes one-to-one.
pub fn match_layout<'a>(layout: &'a Layout, connected: &[Identity]) -> Option<Vec<&'a Kept>> {
    if layout.len() != connected.len() {
        return None;
    }
    let mut used = vec![false; layout.len()];
    let mut matched: Vec<Option<&'a Kept>> = vec![None; connected.len()];
    for (slot, identity) in connected.iter().enumerate() {
        if let Some(index) = layout.iter().enumerate().position(|(index, kept)| {
            !used[index]
                && kept.identity.same_as(identity)
                && kept.identity.connector == identity.connector
        }) {
            used[index] = true;
            matched[slot] = Some(&layout[index]);
        }
    }
    for (slot, identity) in connected.iter().enumerate() {
        if matched[slot].is_some() {
            continue;
        }
        let index = layout
            .iter()
            .enumerate()
            .position(|(index, kept)| !used[index] && kept.identity.same_as(identity))?;
        used[index] = true;
        matched[slot] = Some(&layout[index]);
    }
    matched.into_iter().collect()
}

fn same_displays(connected: &[Identity], layout: &Layout) -> bool {
    match_layout(layout, connected).is_some()
}

/// The layout kept for exactly these displays.
pub fn layout_for<'a>(layouts: &'a [Layout], connected: &[Identity]) -> Option<&'a Layout> {
    layouts
        .iter()
        .find(|layout| same_displays(connected, layout))
}

/// The display in a layout that is this one, preferring the one on the same
/// connector among look-alikes.
pub fn kept_in<'a>(layout: &'a Layout, identity: &Identity) -> Option<&'a Kept> {
    let mut alike = layout.iter().filter(|kept| kept.identity.same_as(identity));
    let first = alike.next()?;
    Some(
        std::iter::once(first)
            .chain(alike)
            .find(|kept| kept.identity.connector == identity.connector)
            .unwrap_or(first),
    )
}

/// The layouts kept.
pub fn load() -> Vec<Layout> {
    Store::desktop().get::<Displays>().layouts
}

/// Takes the place of any layout kept for the same displays. False when it
/// could not be kept.
pub fn save(layout: Layout) -> bool {
    let identities: Vec<Identity> = layout.iter().map(|kept| kept.identity.clone()).collect();
    let kept = Store::desktop().update::<Displays>(|displays| {
        displays
            .layouts
            .retain(|kept| !same_displays(&identities, kept));
        displays.layouts.push(layout);
    });
    kept.inspect_err(|error| tracing::warn!("the displays' layout was not kept: {error}"))
        .is_ok()
}

#[cfg(test)]
mod tests;
