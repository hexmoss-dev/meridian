//! Shared single-flight cache of installed desktop entries so pages do not
//! repeatedly scan application directories.

use std::{cell::RefCell, rc::Rc, sync::Arc};

use meridian_desktop::DesktopEntry;

type Waiter = Box<dyn FnOnce(Arc<[DesktopEntry]>)>;

enum State {
    Idle,
    Loading(Vec<Waiter>),
    Ready(Arc<[DesktopEntry]>),
}

pub struct AppCatalog {
    state: RefCell<State>,
}

impl AppCatalog {
    pub fn new() -> Rc<Self> {
        Rc::new(Self {
            state: RefCell::new(State::Idle),
        })
    }

    pub fn cached(&self) -> Option<Arc<[DesktopEntry]>> {
        match &*self.state.borrow() {
            State::Ready(entries) => Some(Arc::clone(entries)),
            State::Idle | State::Loading(_) => None,
        }
    }

    pub fn warm(self: &Rc<Self>) {
        let mut state = self.state.borrow_mut();
        if !matches!(*state, State::Idle) {
            return;
        }
        *state = State::Loading(Vec::new());
        drop(state);
        self.spawn_load();
    }

    pub fn get(self: &Rc<Self>, ready: impl FnOnce(Arc<[DesktopEntry]>) + 'static) {
        let mut state = self.state.borrow_mut();
        match &mut *state {
            State::Ready(entries) => {
                let entries = Arc::clone(entries);
                drop(state);
                ready(entries);
            }
            State::Loading(waiters) => waiters.push(Box::new(ready)),
            State::Idle => {
                *state = State::Loading(vec![Box::new(ready)]);
                drop(state);
                self.spawn_load();
            }
        }
    }

    fn spawn_load(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        meridian_loop::spawn(async move {
            let entries: Arc<[DesktopEntry]> =
                meridian_loop::off_thread(meridian_desktop::apps::all)
                    .await
                    .unwrap_or_default()
                    .into();
            let Some(catalog) = weak.upgrade() else {
                return;
            };
            let waiters = match std::mem::replace(
                &mut *catalog.state.borrow_mut(),
                State::Ready(Arc::clone(&entries)),
            ) {
                State::Loading(waiters) => waiters,
                State::Idle | State::Ready(_) => Vec::new(),
            };
            for waiter in waiters {
                waiter(Arc::clone(&entries));
            }
        });
    }
}

/// Finds an app by desktop id or app id in an in-memory catalog slice.
pub fn find_in<'a>(entries: &'a [DesktopEntry], id: &str) -> Option<&'a DesktopEntry> {
    if id.contains('/') {
        return None;
    }
    entries.iter().find(|entry| {
        if id.ends_with(".desktop") {
            entry.id() == id
        } else {
            entry.app_id() == id
        }
    })
}

/// Looks up `id` in `entries` when loaded, falling back to a single-file disk lookup.
pub fn find_or_disk(entries: Option<&[DesktopEntry]>, id: &str) -> Option<DesktopEntry> {
    match entries {
        Some(entries) => find_in(entries, id).cloned(),
        None => meridian_desktop::apps::find(id),
    }
}
