use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

use futures_util::StreamExt;
use meridian_locale::tr;
use meridian_loop::bus::{Properties, get, path_of, paths_of};
use meridian_services::nm::{
    self, ACCESS_POINT, ACTIVE, MANAGER, PATH, SERVICE, VPN_TYPES, WIRELESS, coming_up,
    strongest_access_points,
};
use serde::Serialize;
use zbus::{Connection, Message as BusMessage, zvariant::DynamicType};

use super::{CONNECTION_ACTIVATED, NetworkEvent, Snapshot, Vpn};

pub(super) async fn call_checked(
    connection: &Connection,
    path: &str,
    interface: &str,
    method: &str,
    body: impl Serialize + DynamicType,
) -> zbus::Result<()> {
    connection
        .call_method(Some(SERVICE), path, Some(interface), method, &body)
        .await?;
    Ok(())
}

pub(super) fn call(
    connection: &Connection,
    path: &str,
    interface: &str,
    method: &str,
    body: impl Serialize + DynamicType + 'static,
) {
    let connection = connection.clone();
    let (path, interface, method) = (path.to_owned(), interface.to_owned(), method.to_owned());
    meridian_loop::spawn(async move {
        if let Err(error) = call_checked(&connection, &path, &interface, &method, body).await {
            tracing::warn!("NetworkManager refused: {error}");
        }
    });
}

async fn properties(connection: &Connection, path: &str, interface: &str) -> Properties {
    meridian_loop::bus::properties(connection, SERVICE, path, interface).await
}

pub(super) fn should_forward_strength(path: &str, watch_all: bool, active_point: &str) -> bool {
    watch_all || path == active_point
}

pub(super) async fn said(
    connection: &Connection,
    watch_all: Rc<Cell<bool>>,
    active_point: Rc<RefCell<String>>,
) -> zbus::Result<impl futures_util::Stream<Item = NetworkEvent> + use<>> {
    let said = meridian_loop::bus::signals_of(connection, SERVICE).await?;
    Ok(said.filter_map(move |signal| {
        let told = (|| {
            let header = signal.header();
            let path = header.path()?.as_str();
            if path != PATH
                && !path
                    .strip_prefix(PATH)
                    .is_some_and(|rest| rest.starts_with('/'))
            {
                return None;
            }
            match header.member()?.as_str() {
                "PropertiesChanged" => {
                    match properties_changed(path, header.interface()?.as_str(), &signal) {
                        Some(NetworkEvent::Strength(ap, _))
                            if !should_forward_strength(
                                &ap,
                                watch_all.get(),
                                &active_point.borrow(),
                            ) =>
                        {
                            None
                        }
                        other => other,
                    }
                }
                "DeviceAdded" | "DeviceRemoved" | "AccessPointAdded" | "AccessPointRemoved"
                | "StateChanged" | "NewConnection" | "ConnectionRemoved" | "Updated" => {
                    Some(NetworkEvent::Changed)
                }
                _ => None,
            }
        })();
        std::future::ready(told)
    }))
}

fn properties_changed(path: &str, interface: &str, signal: &BusMessage) -> Option<NetworkEvent> {
    let body = signal.body();
    let (interface, changed) = match body.deserialize::<(String, Properties, Vec<String>)>() {
        Ok((interface, changed, invalidated)) if invalidated.is_empty() => (interface, changed),
        Ok(_) => return Some(NetworkEvent::Changed),
        Err(_) => (
            interface.to_owned(),
            body.deserialize::<(Properties,)>().ok()?.0,
        ),
    };
    if interface == WIRELESS
        && !changed
            .keys()
            .any(|key| key == "AccessPoints" || key == "ActiveAccessPoint")
    {
        return None;
    }
    if interface != ACCESS_POINT
        || changed
            .keys()
            .any(|key| key != "Strength" && key != "LastSeen")
    {
        return Some(NetworkEvent::Changed);
    }
    let strength = get::<u8>(&changed, "Strength")?;
    Some(NetworkEvent::Strength(path.to_owned(), strength))
}

pub(super) async fn snapshot(connection: &Connection) -> Snapshot {
    let manager = properties(connection, PATH, MANAGER).await;
    let devices = nm::read_devices(connection, &paths_of(&manager, "Devices")).await;
    let mut snapshot = Snapshot {
        read: true,
        wifi_on: get(&manager, "WirelessEnabled").unwrap_or(false),
        primary: get(&manager, "PrimaryConnectionType").unwrap_or_default(),
        links: devices.links,
        ..Snapshot::default()
    };
    if let Some((path, state)) = devices.wifi_device {
        snapshot.wifi_coming_up = coming_up(state);
        let (active_point, in_reach) = nm::read_access_points(connection, &path).await;
        snapshot.active_point = active_point;
        snapshot.in_reach = in_reach;
        snapshot.wifi_device = Some(path);
    }
    snapshot.points = strongest_access_points(&snapshot.in_reach, &snapshot.active_point);
    let saved = nm::saved_connections(connection).await;
    snapshot.gsm = meridian_modem::Gsm::among(&saved);
    (snapshot.vpns, snapshot.tunnel_up) =
        vpns(connection, &paths_of(&manager, "ActiveConnections"), saved).await;
    snapshot
}

async fn vpns(
    connection: &Connection,
    actives: &[String],
    saved: Vec<(String, HashMap<String, Properties>)>,
) -> (Vec<Vpn>, bool) {
    let mut up = HashMap::new();
    let mut tunnel_up = false;
    for active in actives {
        let properties = properties(connection, active, ACTIVE).await;
        let kind: String = get(&properties, "Type").unwrap_or_default();
        tunnel_up |= get::<u32>(&properties, "State") == Some(CONNECTION_ACTIVATED)
            && (get(&properties, "Vpn").unwrap_or(false) || VPN_TYPES.contains(&kind.as_str()));
        up.insert(
            path_of(&properties, "Connection"),
            (
                active.clone(),
                get::<u32>(&properties, "State").unwrap_or(0),
            ),
        );
    }
    let mut vpns: Vec<Vpn> = saved
        .into_iter()
        .filter_map(|(path, settings)| {
            let about = settings.get("connection")?;
            let kind: String = get(about, "type")?;
            VPN_TYPES.contains(&kind.as_str()).then(|| Vpn {
                name: get(about, "id").unwrap_or_else(|| tr!("vpn")),
                active: up.remove(&path),
                path,
            })
        })
        .collect();
    vpns.sort_by(|a, b| a.name.cmp(&b.name));
    tunnel_up |= vpns.iter().any(Vpn::up);
    (vpns, tunnel_up)
}

pub(super) async fn saved_connection(connection: &Connection, ssid: &str) -> Option<String> {
    nm::saved_connections(connection)
        .await
        .into_iter()
        .find(|(_, settings)| {
            settings
                .get("802-11-wireless")
                .and_then(|wireless| get::<Vec<u8>>(wireless, "ssid"))
                .as_deref()
                == Some(ssid.as_bytes())
        })
        .map(|(path, _)| path)
}
