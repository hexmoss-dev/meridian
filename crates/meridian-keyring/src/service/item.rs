use std::{
    collections::{BTreeMap, HashMap},
    rc::Rc,
};

use zbus::zvariant::{self, OwnedObjectPath, OwnedValue, Value};

use super::{
    APP_ATTRIBUTE, Answer, COLLECTION, Call, ChangeError, Daemon, FAILED, INVALID_ARGS, IS_LOCKED,
    ITEM, LIMITS_EXCEEDED, NO_SUCH_OBJECT, Refusal, Return, SERVICE, Target, UNKNOWN_METHOD,
    access_denied,
    collection::{collection_path, item_path, object_path, object_paths},
    no_such_object,
    session::own_session,
};

// Caps total secret bytes encoded in one GetSecrets response so repeated or
// bulk requests cannot exhaust CPU or memory on the main loop.
const MAX_GET_SECRETS_BYTES: usize = 16 * 1024 * 1024;
use crate::{
    crypto::Sealed,
    keyring::{self, Attributes, Draft, Keyring, KeyringError},
    sessions::{Secret, owned},
};

impl Daemon {
    pub(super) fn properties_call(self: &Rc<Self>, call: &Call<'_>) -> Answer {
        let app_id = call.caller.sandbox_app()?;
        if let Some(app_id) = app_id
            && let Some(Target::Item(id, number)) = self.resolve(call.path)
            && !self.item_owned_by(&id, number, app_id)
        {
            return Err(access_denied());
        }
        let names = |interface: &str| {
            let names = property_names(interface);
            if self.interface_at(call.path) == Some(interface) && !names.is_empty() {
                Ok(names)
            } else {
                Err(Refusal::new(
                    INVALID_ARGS,
                    format!("no interface {interface} with properties at {}", call.path),
                ))
            }
        };
        match call.member {
            "Get" => {
                let (interface, name) = call.args::<(String, String)>()?;
                if !names(&interface)?.contains(&name.as_str()) {
                    return Err(Refusal::new(INVALID_ARGS, format!("no property {name}")));
                }
                Ok(Return::with((
                    self.property_or_empty(call.path, &interface, &name, app_id),
                )))
            }
            "GetAll" => {
                let (interface,) = call.args::<(String,)>()?;
                let all: HashMap<&str, OwnedValue> = names(&interface)?
                    .iter()
                    .map(|&name| {
                        (
                            name,
                            self.property_or_empty(call.path, &interface, name, app_id),
                        )
                    })
                    .collect();
                Ok(Return::with((all,)))
            }
            "Set" => {
                let (interface, name, value) = call.args::<(String, String, OwnedValue)>()?;
                names(&interface)?;
                if app_id.is_some() && interface == COLLECTION {
                    return Err(access_denied());
                }
                self.set_property(call.path, &interface, &name, &value, app_id)?;
                Ok(Return::empty())
            }
            member => Err(Refusal::new(UNKNOWN_METHOD, format!("no method {member}"))),
        }
    }

    fn property_or_empty(
        &self,
        path: &str,
        interface: &str,
        name: &str,
        app_id: Option<&str>,
    ) -> OwnedValue {
        self.property(path, interface, name, app_id)
            .unwrap_or_else(|| empty_property(interface, name))
    }

    pub(super) fn item_owned_by(&self, id: &str, number: u32, app_id: &str) -> bool {
        self.with_keyring(id, |keyring| {
            keyring.item_matches(number, APP_ATTRIBUTE, app_id)
        })
        .unwrap_or(false)
    }

    pub(super) fn get_secrets(
        &self,
        sender: &str,
        app_id: Option<&str>,
        items: &[OwnedObjectPath],
        session: &str,
    ) -> Answer {
        if items.len() > crate::format::MAX_ITEMS {
            return Err(Refusal::new(
                INVALID_ARGS,
                format!(
                    "at most {} items may be requested at once",
                    crate::format::MAX_ITEMS
                ),
            ));
        }
        let sessions = self.sessions.borrow();
        let session = own_session(&sessions, sender, session)?;
        let mut secrets: HashMap<OwnedObjectPath, Secret> = HashMap::new();
        let mut total_bytes: usize = 0;
        for path in items {
            if secrets.contains_key(path) {
                continue;
            }
            let Some(Target::Item(id, number)) = self.resolve(path.as_str()) else {
                continue;
            };
            if !app_id.is_none_or(|app| self.item_owned_by(&id, number, app)) {
                continue;
            }
            let Some(secret_len) = self
                .with_keyring(&id, |keyring| {
                    keyring.item(number).map(|item| item.secret.len())
                })
                .flatten()
            else {
                continue;
            };
            total_bytes = total_bytes.saturating_add(secret_len);
            if total_bytes > MAX_GET_SECRETS_BYTES {
                return Err(Refusal::new(
                    LIMITS_EXCEEDED,
                    format!("GetSecrets response exceeds {MAX_GET_SECRETS_BYTES} bytes"),
                ));
            }
            let encoded = self
                .with_keyring(&id, |keyring| {
                    keyring.item(number).map(|item| {
                        let plain = item
                            .secret
                            .try_reveal()
                            .map_err(|error| Refusal::new(FAILED, error.to_string()))?;
                        session
                            .encode(&plain, &item.content_type)
                            .map_err(|error| Refusal::new(FAILED, error.to_string()))
                    })
                })
                .flatten();
            if let Some(encoded) = encoded {
                secrets.insert(path.clone(), encoded?);
            }
        }
        Ok(Return::with((secrets,)))
    }

    pub(super) fn create_item(
        self: &Rc<Self>,
        sender: &str,
        app_id: Option<&str>,
        id: &str,
        properties: &HashMap<String, OwnedValue>,
        secret: &Secret,
        replace: bool,
    ) -> Answer {
        let label = text_property(properties, &format!("{ITEM}.Label"));
        let mut attributes = properties
            .get(&format!("{ITEM}.Attributes"))
            .and_then(attributes_of)
            .unwrap_or_default();
        if let Some(app_id) = app_id {
            attributes.insert(APP_ATTRIBUTE.to_owned(), app_id.to_owned());
        }
        let (plain, content_type) = {
            let sessions = self.sessions.borrow();
            let session = own_session(&sessions, sender, secret.session.as_str())?;
            keyring::check_label(&label).map_err(|error| keyring_refusal(&error))?;
            keyring::check_attributes(&attributes).map_err(|error| keyring_refusal(&error))?;
            session
                .decode(secret)
                .map_err(|error| Refusal::new(INVALID_ARGS, error.to_string()))?
        };
        let draft = seal_draft(label, attributes, content_type, &plain, Sealed::new)?;
        let path = self.put_item(id, draft, replace)?;
        Ok(Return::with((object_path(&path), object_path("/"))))
    }

    /// Adds `draft` to keyring `id`, or with `replace` puts it in place of
    /// an item with the same attributes, and saves; the item's path.
    pub fn put_item(
        self: &Rc<Self>,
        id: &str,
        draft: Draft,
        replace: bool,
    ) -> Result<String, Refusal> {
        let (number, new) = self
            .mutate_and_save(id, |keyring| keyring.create_item(draft, replace))
            .map_err(|error| change_refusal(&error, &collection_path(id)))?;
        let path = item_path(id, number);
        self.sync_objects();
        for collection in self.collection_paths(id) {
            let signal = if new { "ItemCreated" } else { "ItemChanged" };
            self.emit(&collection, COLLECTION, signal, &(object_path(&path),));
        }
        self.collection_changed(id);
        Ok(path)
    }

    pub(super) fn item_call(self: &Rc<Self>, call: &Call<'_>) -> Answer {
        let app_id = call.caller.sandbox_app()?;
        let (sender, path) = (call.sender, call.path);
        let Some(Target::Item(id, number)) = self.resolve(path) else {
            return Err(no_such_object(path));
        };
        if let Some(app_id) = app_id
            && !self.item_owned_by(&id, number, app_id)
        {
            return Err(access_denied());
        }
        if self.with_keyring(&id, Keyring::is_locked).unwrap_or(true) {
            return Err(Refusal::new(IS_LOCKED, format!("{path} is locked")));
        }
        match call.member {
            "Delete" => {
                self.mutate_and_save(&id, |keyring| keyring.delete_item(number))
                    .map_err(|error| change_refusal(&error, path))?;
                self.sync_objects();
                for collection in self.collection_paths(&id) {
                    self.emit(
                        &collection,
                        COLLECTION,
                        "ItemDeleted",
                        &(object_path(&item_path(&id, number)),),
                    );
                }
                self.collection_changed(&id);
                Ok(Return::with((object_path("/"),)))
            }
            "GetSecret" => {
                let (session,) = call.args::<(OwnedObjectPath,)>()?;
                let sessions = self.sessions.borrow();
                let session = own_session(&sessions, sender, session.as_str())?;
                let secret = self
                    .with_keyring(&id, |keyring| {
                        keyring.item(number).map(|item| {
                            let plain = item
                                .secret
                                .try_reveal()
                                .map_err(|error| Refusal::new(FAILED, error.to_string()))?;
                            session
                                .encode(&plain, &item.content_type)
                                .map_err(|error| Refusal::new(FAILED, error.to_string()))
                        })
                    })
                    .flatten()
                    .ok_or_else(|| no_such_object(path))??;
                Ok(Return::with((secret,)))
            }
            "SetSecret" => {
                let (secret,) = call.args::<(Secret,)>()?;
                let (plain, content_type) = {
                    let sessions = self.sessions.borrow();
                    own_session(&sessions, sender, secret.session.as_str())?
                        .decode(&secret)
                        .map_err(|error| Refusal::new(INVALID_ARGS, error.to_string()))?
                };
                if plain.len() > crate::format::MAX_SECRET
                    || content_type.len() > crate::format::MAX_STRING
                {
                    return Err(Refusal::new(
                        INVALID_ARGS,
                        "the secret or its content type is over its bound".to_owned(),
                    ));
                }
                self.change_item(&id, number, |item| {
                    item.secret = Sealed::new(&plain);
                    item.content_type = content_type;
                })?;
                Ok(Return::empty())
            }
            method => Err(Refusal::new(UNKNOWN_METHOD, format!("no method {method}"))),
        }
    }

    fn change_item(
        self: &Rc<Self>,
        id: &str,
        number: u32,
        change: impl FnOnce(&mut crate::format::Item),
    ) -> Result<(), Refusal> {
        self.mutate_and_save(id, |keyring| keyring.change_item(number, change))
            .map_err(|error| change_refusal(&error, &item_path(id, number)))?;
        let path = item_path(id, number);
        for collection in self.collection_paths(id) {
            self.emit(
                &collection,
                COLLECTION,
                "ItemChanged",
                &(object_path(&path),),
            );
        }
        self.collection_changed(id);
        Ok(())
    }

    fn property(
        &self,
        path: &str,
        interface: &str,
        property: &str,
        app_id: Option<&str>,
    ) -> Option<OwnedValue> {
        if interface == SERVICE {
            return (property == "Collections").then(|| owned(self.collections()));
        }
        match (self.resolve(path)?, interface) {
            (Target::Collection(id), COLLECTION) => {
                self.with_keyring(&id, |keyring| match property {
                    "Items" => {
                        let numbers = match app_id {
                            Some(app) => keyring.search(&BTreeMap::from([(
                                APP_ATTRIBUTE.to_owned(),
                                app.to_owned(),
                            )])),
                            None => keyring.item_ids(),
                        };
                        Some(owned(object_paths(
                            numbers.into_iter().map(|number| item_path(&id, number)),
                        )))
                    }
                    "Label" => Some(owned(keyring.label())),
                    "Locked" => Some(owned(keyring.is_locked())),
                    "Created" => Some(owned(keyring.created())),
                    "Modified" => Some(owned(keyring.modified())),
                    _ => None,
                })?
            }
            (Target::Item(id, number), ITEM) => self.with_keyring(&id, |keyring| {
                let item = keyring.item(number);
                match property {
                    "Locked" => Some(owned(keyring.is_locked())),
                    "Attributes" => Some(owned(zvariant::Dict::from(
                        item.map(|item| item.attributes.clone()).unwrap_or_default(),
                    ))),
                    "Label" => Some(owned(item.map_or("", |item| item.label.as_str()))),
                    "Type" => Some(owned(
                        item.and_then(|item| item.attributes.get("xdg:schema"))
                            .map_or("", String::as_str),
                    )),
                    "Created" => Some(owned(item.map_or(0, |item| item.created))),
                    "Modified" => Some(owned(item.map_or(0, |item| item.modified))),
                    _ => None,
                }
            })?,
            _ => None,
        }
    }

    fn set_property(
        self: &Rc<Self>,
        path: &str,
        interface: &str,
        property: &str,
        value: &OwnedValue,
        app_id: Option<&str>,
    ) -> Result<(), Refusal> {
        let invalid = || Refusal::new(INVALID_ARGS, format!("{property} cannot be set so"));
        let text = || <&str>::try_from(value).ok().map(str::to_owned);
        match (self.resolve(path), interface, property) {
            (Some(Target::Collection(id)), COLLECTION, "Label") => {
                let label = text().ok_or_else(invalid)?;
                self.mutate_and_save(&id, |keyring| keyring.set_label(label))
                    .map_err(|error| change_refusal(&error, path))?;
                self.collection_changed(&id);
                Ok(())
            }
            (Some(Target::Item(id, number)), ITEM, "Label") => {
                let label = text().ok_or_else(invalid)?;
                keyring::check_label(&label).map_err(|_| invalid())?;
                self.change_item(&id, number, |item| item.label = label)
            }
            (Some(Target::Item(id, number)), ITEM, "Attributes") => {
                let mut attributes = attributes_of(value).ok_or_else(invalid)?;
                if let Some(app_id) = app_id {
                    attributes.insert(APP_ATTRIBUTE.to_owned(), app_id.to_owned());
                }
                keyring::check_attributes(&attributes).map_err(|_| invalid())?;
                self.change_item(&id, number, |item| item.attributes = attributes)
            }
            // Kept as the xdg:schema attribute, which clients set along.
            (Some(Target::Item(..)), ITEM, "Type") => Ok(()),
            _ => Err(invalid()),
        }
    }
}

fn seal_draft(
    label: String,
    attributes: Attributes,
    content_type: String,
    plain: &[u8],
    seal: impl FnOnce(&[u8]) -> Sealed,
) -> Result<Draft, Refusal> {
    Draft::check_parts(&label, &attributes, &content_type, plain.len())
        .map_err(|error| keyring_refusal(&error))?;
    Ok(Draft {
        label,
        attributes,
        content_type,
        secret: seal(plain),
    })
}

fn property_names(interface: &str) -> &'static [&'static str] {
    match interface {
        SERVICE => &["Collections"],
        COLLECTION => &["Items", "Label", "Locked", "Created", "Modified"],
        ITEM => &[
            "Locked",
            "Attributes",
            "Label",
            "Type",
            "Created",
            "Modified",
        ],
        _ => &[],
    }
}

fn attributes_of(value: &OwnedValue) -> Option<Attributes> {
    let value = Value::from(value.try_clone().ok()?);
    Attributes::try_from(zvariant::Dict::try_from(value).ok()?).ok()
}

pub(super) fn text_property(properties: &HashMap<String, OwnedValue>, name: &str) -> String {
    properties
        .get(name)
        .and_then(|value| <&str>::try_from(value).ok())
        .map(str::to_owned)
        .unwrap_or_default()
}

fn change_refusal(error: &ChangeError, path: &str) -> Refusal {
    match error {
        ChangeError::Gone(_) => no_such_object(path),
        ChangeError::Keyring(error) => keyring_refusal(error),
        _ => Refusal::new(FAILED, error.to_string()),
    }
}

fn keyring_refusal(error: &KeyringError) -> Refusal {
    match error {
        KeyringError::Locked => Refusal::new(IS_LOCKED, error.to_string()),
        KeyringError::NoSuchItem(_) => Refusal::new(NO_SUCH_OBJECT, error.to_string()),
        KeyringError::TooLarge(_) | KeyringError::Full => {
            Refusal::new(INVALID_ARGS, error.to_string())
        }
        _ => Refusal::new(FAILED, error.to_string()),
    }
}

fn empty_property(interface: &str, property: &str) -> OwnedValue {
    match (interface, property) {
        (_, "Collections" | "Items") => owned(Vec::<OwnedObjectPath>::new()),
        (_, "Locked") => owned(true),
        (_, "Created" | "Modified") => owned(0u64),
        (_, "Attributes") => owned(zvariant::Dict::from(Attributes::new())),
        _ => owned(""),
    }
}

#[cfg(test)]
mod tests;
