//! Notifications programs have the shell post for them: one clicked opens
//! the card of the applet it came from, as the shell's own do.

use meridian_locale::tr;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::{Rc, Weak},
};

use futures_util::{Stream, StreamExt};
use serde_json::{Map, Value};

use super::Program;
use crate::notify;

// Upper bound on tracked applet notification IDs so unique IDs cannot grow
// unboundedly when NotificationClosed signals are dropped or never sent.
const MAX_TRACKED_NOTICES: usize = 256;

thread_local! {
    static POSTED: Rc<Posted> = Rc::default();
}

#[derive(Default)]
struct Posted {
    told: RefCell<HashMap<u32, (Weak<Program>, String)>>,
    hearing: Cell<bool>,
}

/// Posts the notification `notice` describes for `program`: in place of
/// the one before of the same id.
pub fn post(program: &Rc<Program>, notice: &Map<String, Value>) {
    let text = |key: &str| {
        notice
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let (id, summary, body) = (text("id"), text("summary"), text("body"));
    let icon = Some(text("icon"))
        .filter(|icon| !icon.is_empty())
        .unwrap_or_else(|| program.icon());
    let icon = if icon.starts_with('/') {
        meridian_desktop::exec::uri_of_path(std::path::Path::new(&icon))
    } else {
        icon
    };
    let program = Rc::downgrade(program);
    meridian_loop::spawn(async move {
        let posted = POSTED.with(Rc::clone);
        posted.hear().await;
        let Some(name) = program.upgrade().map(|program| program.name().to_owned()) else {
            return;
        };
        let open = tr!("open");
        let notice = notify::Notice {
            app: &name,
            replaces: posted.earlier(&program, &id),
            icon: &icon,
            summary: &summary,
            body: &body,
            actions: &["default", &open],
            hints: HashMap::new(),
        };
        match notify::post(notice).await {
            Ok(shown) => {
                posted.record(shown, program, id);
            }
            Err(error) => tracing::warn!("{summary} was not posted: {error}"),
        }
    });
}

impl Posted {
    fn record(&self, shown: u32, program: Weak<Program>, id: String) {
        let mut told = self.told.borrow_mut();
        told.retain(|_, (of, given)| {
            of.strong_count() > 0 && !(Weak::ptr_eq(of, &program) && given == &id)
        });
        if told.len() >= MAX_TRACKED_NOTICES
            && let Some(&oldest) = told.keys().min()
        {
            told.remove(&oldest);
        }
        told.insert(shown, (program, id));
    }

    fn earlier(&self, program: &Weak<Program>, id: &str) -> u32 {
        self.told
            .borrow()
            .iter()
            .find(|(_, (of, given))| Weak::ptr_eq(of, program) && given == id)
            .map_or(0, |(&posted, _)| posted)
    }

    async fn hear(self: &Rc<Self>) {
        self.hear_with(notify::follow).await;
    }

    async fn hear_with<F, Fut, S>(self: &Rc<Self>, follow: F)
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = zbus::Result<S>>,
        S: Stream<Item = notify::Event> + 'static,
    {
        if self.hearing.replace(true) {
            return;
        }
        let heard = match follow().await {
            Ok(heard) => heard,
            Err(error) => {
                self.hearing.set(false);
                tracing::warn!("clicks on applets' notifications are not heard: {error}");
                return;
            }
        };
        let weak = Rc::downgrade(self);
        meridian_loop::spawn(async move {
            let mut heard = std::pin::pin!(heard);
            while let Some(heard) = heard.next().await {
                let Some(posted) = weak.upgrade() else {
                    return;
                };
                match heard {
                    notify::Event::Invoked(id, action) if action == "default" => {
                        let program = posted.told.borrow().get(&id).map(|(of, _)| of.clone());
                        if let Some(program) = program.and_then(|program| program.upgrade()) {
                            program.ask_open();
                        }
                    }
                    notify::Event::Closed(id) => {
                        posted.told.borrow_mut().remove(&id);
                    }
                    notify::Event::Invoked(..) => {}
                }
            }
            if let Some(posted) = weak.upgrade() {
                posted.hearing.set(false);
            }
        });
    }
}

#[cfg(test)]
mod tests;
