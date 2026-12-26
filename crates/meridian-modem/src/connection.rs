//! The connection `NetworkManager` keeps for a SIM's mobile data.

use std::collections::HashMap;

use meridian_loop::bus::{Properties, get, owned};
use zbus::zvariant::OwnedValue;

use crate::{AccessPoint, Sim};

/// A saved connection's settings, as `NetworkManager` gives and takes them.
pub type Settings = HashMap<String, Properties>;

/// A connection over a modem saved in `NetworkManager`.
#[derive(Debug, Clone, PartialEq)]
pub struct Gsm {
    pub path: String,
    pub settings: Settings,
}

impl Gsm {
    /// The connections over a modem among those `saved`, each by its path.
    pub fn among(saved: &[(String, Settings)]) -> Vec<Self> {
        saved
            .iter()
            .filter(|(_, settings)| {
                (settings.get("connection"))
                    .and_then(|about| get::<String>(about, "type"))
                    .is_some_and(|kind| kind == "gsm")
            })
            .map(|(path, settings)| Self {
                path: path.clone(),
                settings: settings.clone(),
            })
            .collect()
    }

    /// Of `saved`, the connection for the SIM numbered `iccid`: the one made
    /// for it, else the first made for no SIM in particular.
    pub fn for_sim<'a>(saved: &'a [Self], iccid: Option<&str>) -> Option<&'a Self> {
        let iccid = iccid.filter(|iccid| !iccid.is_empty());
        saved
            .iter()
            .find(|gsm| iccid.is_some() && gsm.sim().as_deref() == iccid)
            .or_else(|| saved.iter().find(|gsm| gsm.sim().is_none()))
    }

    /// The settings of a connection for `sim` to `point`: coming up by
    /// itself, never on another operator's network, and for that SIM alone.
    /// It is named after the operator, or `unnamed` when neither tells one.
    pub fn settings_for(sim: &Sim, point: &AccessPoint, unnamed: &str) -> Settings {
        let name = [point.operator.as_str(), sim.operator.as_str(), unnamed]
            .into_iter()
            .find(|name| !name.is_empty())
            .unwrap_or_default();
        let mut gsm = Properties::from([("home-only".to_owned(), owned(true))]);
        if !sim.iccid.is_empty() {
            gsm.insert("sim-id".to_owned(), owned(sim.iccid.as_str()));
        }
        reach(&mut gsm, point);
        HashMap::from([
            (
                "connection".to_owned(),
                Properties::from([
                    ("id".to_owned(), owned(name)),
                    ("type".to_owned(), owned("gsm")),
                    ("uuid".to_owned(), uuid()),
                    ("autoconnect".to_owned(), owned(true)),
                ]),
            ),
            ("gsm".to_owned(), gsm),
        ])
    }

    /// Its settings as those of a connection of its own to `point`, to take
    /// its place: `Update` would keep a password the access point before
    /// had for one that has none.
    pub fn moved_to(&self, point: &AccessPoint) -> Settings {
        let mut settings = self.settings.clone();
        settings
            .entry("connection".to_owned())
            .or_default()
            .insert("uuid".to_owned(), uuid());
        reach(settings.entry("gsm".to_owned()).or_default(), point);
        settings
    }

    fn flag(&self, group: &str, key: &str) -> Option<bool> {
        get(self.settings.get(group)?, key)
    }

    fn text(&self, key: &str) -> String {
        (self.settings.get("gsm"))
            .and_then(|gsm| get(gsm, key))
            .unwrap_or_default()
    }

    /// Whether it comes up by itself, which is what switches mobile data:
    /// taking the device down alone lasts only until `NetworkManager`
    /// starts again.
    pub fn comes_up(&self) -> bool {
        self.flag("connection", "autoconnect").unwrap_or(true)
    }

    pub fn roams(&self) -> bool {
        !self.flag("gsm", "home-only").unwrap_or(false)
    }

    /// The number of the SIM it is for, when it is for one only.
    pub fn sim(&self) -> Option<String> {
        Some(self.text("sim-id")).filter(|sim| !sim.is_empty())
    }

    /// The name of the access point it goes through.
    pub fn apn(&self) -> String {
        self.text("apn")
    }

    pub fn username(&self) -> String {
        self.text("username")
    }

    /// The code of the network it is kept to, when it is kept to one.
    pub fn network(&self) -> Option<String> {
        Some(self.text("network-id")).filter(|network| !network.is_empty())
    }

    /// Its settings with one changed, or taken out for none, as `Update`
    /// takes them. Its secrets are not among them, and `NetworkManager`
    /// keeps those it has.
    pub fn with(&self, group: &str, key: &str, value: Option<OwnedValue>) -> Settings {
        let mut settings = self.settings.clone();
        let changed = settings.entry(group.to_owned()).or_default();
        match value {
            Some(value) => changed.insert(key.to_owned(), value),
            None => changed.remove(key),
        };
        settings
    }
}

fn uuid() -> OwnedValue {
    owned(uuid::Uuid::new_v4().to_string())
}

fn reach(gsm: &mut Properties, point: &AccessPoint) {
    gsm.insert("apn".to_owned(), owned(point.apn.as_str()));
    gsm.remove("password-flags");
    for (key, value) in [("username", &point.username), ("password", &point.password)] {
        if value.is_empty() {
            gsm.remove(key);
        } else {
            gsm.insert(key.to_owned(), owned(value.as_str()));
        }
    }
}

#[cfg(test)]
mod tests;
