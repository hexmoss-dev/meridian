//! The secret settings of program applets, kept in the user's default
//! keyring through the Secret Service, one item for each setting of each
//! instance. Only the program the instance runs is handed them.

use std::collections::HashMap;

use meridian_loop::bus;
use meridian_services::secret::{self, SecretError};
use zeroize::Zeroizing;

/// The schema the applets' secrets are kept under in the keyring.
pub const SCHEMA: &str = "io.github.meridian_de.Applet";
const INSTANCE: &str = "instance";
const KEY: &str = "key";

/// The secrets kept for `instance`, by the key of their setting; none
/// while there is no keyring to keep them in.
///
/// # Errors
/// When the Secret Service cannot be reached, or the keyring is locked and
/// the user does not unlock it.
pub async fn read(instance: &str) -> Result<HashMap<String, Zeroizing<String>>, SecretError> {
    let bus = bus::session().await?;
    let Some(collection) = secret::default_collection(&bus, false, None).await? else {
        return Ok(HashMap::new());
    };
    secret::unlock(&bus, &collection, None).await?;
    let items = secret::search_items(
        &bus,
        &collection,
        &[(INSTANCE, instance), ("xdg:schema", SCHEMA)],
    )
    .await?;
    if items.is_empty() {
        return Ok(HashMap::new());
    }
    let session = secret::open_session(&bus).await?;
    let read = secret::get_secrets(&bus, &session, &items).await;
    secret::close_session(&bus, &session).await;
    let mut kept = HashMap::new();
    for (item, (_, _, value, _)) in read? {
        let value = Zeroizing::new(value);
        let Ok(text) = std::str::from_utf8(&value) else {
            tracing::warn!("the secret at {} is not text", item.as_str());
            continue;
        };
        if let Some(key) = secret::item_attributes(&bus, item.as_str())
            .await?
            .remove(KEY)
        {
            kept.insert(key, Zeroizing::new(text.to_owned()));
        }
    }
    Ok(kept)
}

/// Keeps `secret` as the setting `key` of `instance`, in place of what was
/// kept for it, under `label` in the keyring; a keyring is made when there
/// is none.
///
/// # Errors
/// When the Secret Service cannot be reached, or the user does not unlock
/// or make the keyring.
pub async fn store(
    instance: &str,
    key: &str,
    label: &str,
    secret: &str,
) -> Result<(), SecretError> {
    let bus = bus::session().await?;
    let collection = secret::default_collection(&bus, true, None)
        .await?
        .ok_or(SecretError::NoKeyring)?;
    secret::unlock(&bus, &collection, None).await?;
    let session = secret::open_session(&bus).await?;
    let attributes = [(KEY, key), (INSTANCE, instance), ("xdg:schema", SCHEMA)];
    let outcome = secret::create_item(
        &bus,
        &collection,
        &session,
        label,
        &attributes,
        secret.as_bytes(),
        "text/plain; charset=utf8",
        None,
    )
    .await;
    secret::close_session(&bus, &session).await;
    outcome
}

/// Deletes what is kept for `instance`: the setting `key`'s secret, or with
/// none, all of them.
///
/// # Errors
/// When the Secret Service cannot be reached, or the keyring is locked and
/// the user does not unlock it.
pub async fn delete(instance: &str, key: Option<&str>) -> Result<(), SecretError> {
    let bus = bus::session().await?;
    let Some(collection) = secret::default_collection(&bus, false, None).await? else {
        return Ok(());
    };
    let mut attributes = vec![(INSTANCE, instance), ("xdg:schema", SCHEMA)];
    if let Some(key) = key {
        attributes.push((KEY, key));
    }
    let items = secret::search_items(&bus, &collection, &attributes).await?;
    if items.is_empty() {
        return Ok(());
    }
    secret::unlock(&bus, &collection, None).await?;
    for item in items {
        secret::delete_item(&bus, item.as_str(), None).await?;
    }
    Ok(())
}
