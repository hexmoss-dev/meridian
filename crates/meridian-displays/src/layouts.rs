//! How each set of displays was kept: one layout for every set plugged in
//! together, gone back to whenever that set is plugged in again. Kept in
//! the displays settings.

pub use meridian_config::groups::{DisplayIdentity as Identity, KeptDisplay as Kept};
use meridian_config::{Store, groups::Displays};

/// How the displays of one set were kept.
pub type Layout = Vec<Kept>;

fn same_displays(connected: &[Identity], layout: &Layout) -> bool {
    layout.len() == connected.len()
        && connected
            .iter()
            .all(|identity| layout.iter().any(|kept| kept.identity.same_as(identity)))
        && layout.iter().all(|kept| {
            connected
                .iter()
                .any(|identity| kept.identity.same_as(identity))
        })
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
