use std::{
    collections::{BTreeMap, HashMap},
    rc::Rc,
};

use zbus::zvariant::{OwnedObjectPath, Value};

use super::{
    APP_ATTRIBUTE, Answer, COLLECTION, Call, ChangeError, DEFAULT_ALIAS, Daemon, FAILED,
    INVALID_ARGS, IS_LOCKED, ITEM, LOGIN_ID, NOT_SUPPORTED, ROOT, Refusal, Return, SERVICE,
    SESSION_ID, Target, UNKNOWN_METHOD, access_denied, no_such_object,
};
use crate::{
    keyring::{self, Attributes, Keyring, KeyringError},
    prompt::Action,
    sessions::Secret,
    store,
};

impl Daemon {
    /// Puts a collection object on the bus for each keyring and alias and
    /// an item object for each item, and takes down those that went.
    pub fn sync_objects(self: &Rc<Self>) {
        let mut wanted: BTreeMap<String, &'static str> = BTreeMap::new();
        for keyring in self.keyrings.borrow().iter() {
            for id in keyring.item_ids() {
                wanted.insert(item_path(keyring.id(), id), ITEM);
            }
            wanted.insert(collection_path(keyring.id()), COLLECTION);
        }
        for (name, _) in self.aliases.borrow().iter() {
            wanted.insert(alias_path(name), COLLECTION);
        }
        wanted.insert(alias_path(SESSION_ID), COLLECTION);
        self.exported.replace(wanted);
    }

    /// The keyring an alias stands for.
    pub fn alias(&self, name: &str) -> Option<String> {
        if name == SESSION_ID {
            return Some(SESSION_ID.to_owned());
        }
        self.aliases
            .borrow()
            .iter()
            .find(|(alias, _)| alias == name)
            .map(|(_, id)| id.clone())
            .filter(|id| self.has_keyring(id))
    }

    pub fn set_alias(self: &Rc<Self>, name: &str, id: Option<&str>) -> Result<(), ChangeError> {
        if name == SESSION_ID {
            return Err(ChangeError::SessionAlias);
        }
        {
            let mut aliases = self.aliases.borrow_mut();
            let mut updated = aliases.clone();
            updated.retain(|(alias, _)| alias != name);
            if let Some(id) = id {
                updated.push((name.to_owned(), id.to_owned()));
            }
            self.store
                .save_aliases(&updated)
                .map_err(ChangeError::Aliases)?;
            *aliases = updated;
        }
        self.sync_objects();
        Ok(())
    }

    pub fn has_keyring(&self, id: &str) -> bool {
        self.keyrings
            .borrow()
            .iter()
            .any(|keyring| keyring.id() == id)
    }

    pub fn has_or_creating_keyring(&self, id: &str) -> bool {
        self.has_keyring(id) || self.creating.borrow().contains(id)
    }

    pub(crate) fn reserve_keyring(self: &Rc<Self>, id: &str) -> Option<CreatingKeyring> {
        if self.has_keyring(id) || !self.creating.borrow_mut().insert(id.to_owned()) {
            return None;
        }
        Some(CreatingKeyring {
            daemon: Rc::clone(self),
            id: id.to_owned(),
        })
    }

    pub fn with_keyring<T>(&self, id: &str, read: impl FnOnce(&Keyring) -> T) -> Option<T> {
        self.keyrings
            .borrow()
            .iter()
            .find(|keyring| keyring.id() == id)
            .map(read)
    }

    pub fn with_keyring_mut<T>(
        &self,
        id: &str,
        change: impl FnOnce(&mut Keyring) -> T,
    ) -> Option<T> {
        self.keyrings
            .borrow_mut()
            .iter_mut()
            .find(|keyring| keyring.id() == id)
            .map(change)
    }

    /// What `path` names, aliases followed.
    pub fn resolve(&self, path: &str) -> Option<Target> {
        let (id, rest) = if let Some(rest) = path.strip_prefix(&format!("{ROOT}/collection/")) {
            let (id, rest) = rest
                .split_once('/')
                .map_or((rest, None), |(id, item)| (id, Some(item)));
            (id.to_owned(), rest)
        } else {
            let rest = path.strip_prefix(&format!("{ROOT}/aliases/"))?;
            let (name, rest) = rest
                .split_once('/')
                .map_or((rest, None), |(name, item)| (name, Some(item)));
            (self.alias(name)?, rest)
        };
        match rest {
            None => self.has_keyring(&id).then_some(Target::Collection(id)),
            Some(item) => {
                let number: u32 = item.parse().ok()?;
                self.with_keyring(&id, |keyring| keyring.item_ids().contains(&number))?
                    .then_some(Target::Item(id, number))
            }
        }
    }

    /// Saves a keyring after a change, saying so when it fails.
    pub fn save(&self, id: &str) -> Result<(), ChangeError> {
        let keyrings = self.keyrings.borrow();
        let Some(keyring) = keyrings.iter().find(|keyring| keyring.id() == id) else {
            return Ok(());
        };
        self.store.save(keyring).map_err(|error| {
            tracing::warn!("cannot save the keyring {id}: {error}");
            ChangeError::Save(error)
        })
    }

    /// Mutates keyring `id` and saves it, restoring its previous state if saving fails.
    pub fn mutate_and_save<T>(
        &self,
        id: &str,
        change: impl FnOnce(&mut Keyring) -> Result<T, KeyringError>,
    ) -> Result<T, ChangeError> {
        let mut keyrings = self.keyrings.borrow_mut();
        let keyring = keyrings
            .iter_mut()
            .find(|keyring| keyring.id() == id)
            .ok_or_else(|| ChangeError::Gone(id.to_owned()))?;
        let before = keyring.file().and_then(|_| keyring.snapshot());
        let outcome = change(keyring)?;
        if let Err(error) = self.store.save(keyring) {
            tracing::warn!("cannot save the keyring {id}: {error}");
            if let Some(before) = before {
                keyring.restore(before);
            }
            return Err(ChangeError::Save(error));
        }
        Ok(outcome)
    }

    /// Tells clients a collection's properties changed, at its own path
    /// and each alias's.
    pub fn collection_changed(&self, id: &str) {
        let paths = self.collection_paths(id);
        let changed: HashMap<&str, Value<'static>> = self
            .with_keyring(id, |keyring| {
                HashMap::from([
                    ("Locked", Value::from(keyring.is_locked())),
                    ("Label", Value::from(keyring.label().to_owned())),
                    ("Modified", Value::from(keyring.modified())),
                    (
                        "Items",
                        Value::from(object_paths(
                            keyring
                                .item_ids()
                                .into_iter()
                                .map(|number| item_path(id, number)),
                        )),
                    ),
                ])
            })
            .unwrap_or_default();
        for path in &paths {
            self.outbox.properties_changed(path, COLLECTION, &changed);
        }
        self.emit(
            ROOT,
            SERVICE,
            "CollectionChanged",
            &(object_path(&paths[0]),),
        );
    }

    pub fn collections_changed(&self) {
        let changed = HashMap::from([("Collections", Value::from(self.collections()))]);
        self.outbox.properties_changed(ROOT, SERVICE, &changed);
    }

    pub(super) fn collections(&self) -> Vec<OwnedObjectPath> {
        object_paths(
            self.keyrings
                .borrow()
                .iter()
                .map(|keyring| collection_path(keyring.id())),
        )
    }

    pub(super) fn collection_paths(&self, id: &str) -> Vec<String> {
        let mut paths = vec![collection_path(id)];
        paths.extend(
            self.aliases
                .borrow()
                .iter()
                .filter(|(_, target)| target == id)
                .map(|(name, _)| alias_path(name)),
        );
        if id == SESSION_ID {
            paths.push(alias_path(SESSION_ID));
        }
        paths
    }

    pub(super) fn search_all(
        &self,
        attributes: &Attributes,
    ) -> (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) {
        let (mut unlocked, mut locked) = (Vec::new(), Vec::new());
        for keyring in self.keyrings.borrow().iter() {
            let found = keyring
                .search(attributes)
                .into_iter()
                .map(|number| item_path(keyring.id(), number));
            if keyring.is_locked() {
                locked.extend(found);
            } else {
                unlocked.extend(found);
            }
        }
        (object_paths(unlocked), object_paths(locked))
    }

    pub(super) fn lock_objects(self: &Rc<Self>, objects: &[OwnedObjectPath]) -> Answer {
        if objects.len() > crate::format::MAX_ITEMS {
            return Err(Refusal::new(
                INVALID_ARGS,
                format!(
                    "at most {} objects may be locked at once",
                    crate::format::MAX_ITEMS
                ),
            ));
        }
        let mut locked = Vec::new();
        for path in objects {
            let Some(Target::Collection(id) | Target::Item(id, _)) = self.resolve(path.as_str())
            else {
                continue;
            };
            if self.lock_keyring(&id) {
                locked.push(path.as_str().to_owned());
            }
        }
        Ok(Return::with((object_paths(locked), object_path("/"))))
    }

    pub(super) fn set_alias_call(self: &Rc<Self>, name: &str, collection: &str) -> Answer {
        if !store::is_alias(name) {
            return Err(Refusal::new(
                INVALID_ARGS,
                format!("{name:?} is not an alias name"),
            ));
        }
        let id = match collection {
            "/" => None,
            path => match self.resolve(path) {
                Some(Target::Collection(id)) if id != SESSION_ID => Some(id),
                _ => return Err(no_such_object(path)),
            },
        };
        self.set_alias(name, id.as_deref())
            .map_err(|error| Refusal::new(FAILED, error.to_string()))?;
        Ok(Return::empty())
    }

    pub(super) fn create_collection(
        self: &Rc<Self>,
        sender: &str,
        label: String,
        alias: String,
    ) -> Answer {
        if !alias.is_empty() {
            if !store::is_alias(&alias) {
                return Err(Refusal::new(
                    INVALID_ARGS,
                    format!("{alias:?} is not an alias name"),
                ));
            }
            if let Some(id) = self.alias(&alias) {
                return Ok(Return::with((
                    object_path(&collection_path(&id)),
                    object_path("/"),
                )));
            }
            // The default keyring is the login keyring; one already there
            // only needed the alias back.
            if alias == DEFAULT_ALIAS && self.has_keyring(LOGIN_ID) {
                self.set_alias(DEFAULT_ALIAS, Some(LOGIN_ID))
                    .map_err(|error| Refusal::new(FAILED, error.to_string()))?;
                return Ok(Return::with((
                    object_path(&collection_path(LOGIN_ID)),
                    object_path("/"),
                )));
            }
        }
        keyring::check_label(&label)
            .map_err(|error| Refusal::new(INVALID_ARGS, error.to_string()))?;
        let prompt = self.new_prompt(sender, Action::Create { label, alias })?;
        Ok(Return::with((object_path("/"), object_path(&prompt))))
    }

    pub(super) fn unlock(self: &Rc<Self>, sender: &str, objects: Vec<String>) -> Answer {
        if objects.len() > crate::format::MAX_ITEMS {
            return Err(Refusal::new(
                INVALID_ARGS,
                format!(
                    "at most {} objects may be unlocked at once",
                    crate::format::MAX_ITEMS
                ),
            ));
        }
        let mut unlocked = Vec::new();
        let mut waiting = Vec::new();
        let mut keyrings: Vec<String> = Vec::new();
        for path in objects {
            let Some(Target::Collection(id) | Target::Item(id, _)) = self.resolve(&path) else {
                continue;
            };
            let (locked, broken) = self
                .with_keyring(&id, |keyring| (keyring.is_locked(), keyring.is_broken()))
                .unwrap_or((true, true));
            if !locked {
                unlocked.push(path);
            } else if !broken {
                if !keyrings.contains(&id) {
                    keyrings.push(id);
                }
                waiting.push(path);
            }
        }
        let prompt = if keyrings.is_empty() {
            "/".to_owned()
        } else {
            self.new_prompt(
                sender,
                Action::Unlock {
                    ids: keyrings,
                    objects: waiting,
                },
            )?
        };
        Ok(Return::with((object_paths(unlocked), object_path(&prompt))))
    }

    /// Locks a keyring with a file; the session keyring has no password to
    /// open it again with, so it stays open.
    pub fn lock_keyring(self: &Rc<Self>, id: &str) -> bool {
        if id == SESSION_ID {
            return false;
        }
        let changed = self
            .with_keyring_mut(id, |keyring| {
                let was = keyring.is_locked();
                keyring.lock();
                !was
            })
            .unwrap_or(false);
        if changed {
            self.sync_objects();
            self.collection_changed(id);
        }
        self.with_keyring(id, Keyring::is_locked).unwrap_or(false)
    }

    pub(super) fn collection_call(self: &Rc<Self>, call: &Call<'_>) -> Answer {
        let app_id = call.caller.sandbox_app()?;
        let path = call.path;
        let Some(Target::Collection(id)) = self.resolve(path) else {
            return Err(no_such_object(path));
        };
        match call.member {
            "Delete" => {
                if app_id.is_some() {
                    return Err(access_denied());
                }
                if id == SESSION_ID {
                    return Err(Refusal::new(
                        NOT_SUPPORTED,
                        "the session collection cannot be deleted".to_owned(),
                    ));
                }
                // Only whoever has its password deletes it, and what they
                // delete is kept aside, as a client may delete it by mistake.
                if self.with_keyring(&id, Keyring::is_locked).unwrap_or(true) {
                    return Err(Refusal::new(IS_LOCKED, format!("{path} is locked")));
                }
                let paths = self.collection_paths(&id);
                let removed = {
                    let mut keyrings = self.keyrings.borrow_mut();
                    let at = keyrings.iter().position(|keyring| keyring.id() == id);
                    at.map(|at| keyrings.remove(at))
                };
                if let Some(keyring) = removed {
                    match self.store.set_aside(&keyring) {
                        Ok(aside) => tracing::info!("{id} deleted, kept as {}", aside.display()),
                        Err(error) => {
                            self.keyrings.borrow_mut().push(keyring);
                            return Err(Refusal::new(
                                FAILED,
                                format!("the keyring could not be deleted: {error}"),
                            ));
                        }
                    }
                }
                let names: Vec<String> = self
                    .aliases
                    .borrow()
                    .iter()
                    .filter(|(_, target)| *target == id)
                    .map(|(name, _)| name.clone())
                    .collect();
                for name in names {
                    let _ = self.set_alias(&name, None);
                }
                self.sync_objects();
                self.emit(
                    ROOT,
                    SERVICE,
                    "CollectionDeleted",
                    &(object_path(&paths[0]),),
                );
                self.collections_changed();
                Ok(Return::with((object_path("/"),)))
            }
            "SearchItems" => {
                let (mut attributes,) = call.args::<(Attributes,)>()?;
                if let Some(app_id) = app_id {
                    attributes.insert(APP_ATTRIBUTE.to_owned(), app_id.to_owned());
                }
                let found = self
                    .with_keyring(&id, |keyring| keyring.search(&attributes))
                    .unwrap_or_default();
                Ok(Return::with((object_paths(
                    found.into_iter().map(|number| item_path(&id, number)),
                ),)))
            }
            "CreateItem" => {
                let (properties, secret, replace) =
                    call.args::<(HashMap<String, zbus::zvariant::OwnedValue>, Secret, bool)>()?;
                self.create_item(call.sender, app_id, &id, &properties, &secret, replace)
            }
            method => Err(Refusal::new(UNKNOWN_METHOD, format!("no method {method}"))),
        }
    }

    /// Adds a keyring made or unlocked away from the bus and tells clients.
    pub fn add_keyring(self: &Rc<Self>, keyring: Keyring) {
        let id = keyring.id().to_owned();
        self.keyrings.borrow_mut().push(keyring);
        self.sync_objects();
        self.emit(
            ROOT,
            SERVICE,
            "CollectionCreated",
            &(object_path(&collection_path(&id)),),
        );
        self.collections_changed();
    }
}

pub(crate) struct CreatingKeyring {
    daemon: Rc<Daemon>,
    id: String,
}

impl Drop for CreatingKeyring {
    fn drop(&mut self) {
        self.daemon.creating.borrow_mut().remove(&self.id);
    }
}

pub fn collection_path(id: &str) -> String {
    format!("{ROOT}/collection/{id}")
}

pub fn item_path(id: &str, number: u32) -> String {
    format!("{ROOT}/collection/{id}/{number}")
}

fn alias_path(name: &str) -> String {
    format!("{ROOT}/aliases/{name}")
}

pub fn object_path(path: &str) -> OwnedObjectPath {
    OwnedObjectPath::try_from(path).expect("the daemon's paths are valid object paths")
}

pub fn object_paths(paths: impl IntoIterator<Item = String>) -> Vec<OwnedObjectPath> {
    paths.into_iter().map(|path| object_path(&path)).collect()
}
