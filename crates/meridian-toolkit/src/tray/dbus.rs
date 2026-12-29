use std::{collections::HashMap, rc::Weak, time::Duration};

use futures_util::StreamExt;
use meridian_loop::bus::{self, Outbox, Return};
use zbus::{MessageStream, OwnedObjectPath, OwnedVariant, Variant};

use super::{Inner, State, TrayEvent, TrayPixmap, TraySpec};

const WATCHER_BUS: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";
const WATCHER_IFACE: &str = "org.kde.StatusNotifierWatcher";

pub(super) const ITEM_PATH: &str = "/StatusNotifierItem";
pub(super) const ITEM_IFACE: &str = "org.kde.StatusNotifierItem";

pub(super) const MENU_PATH: &str = "/MenuBar";
pub(super) const MENU_IFACE: &str = "com.canonical.dbusmenu";

/// Timeout for D-Bus calls to `StatusNotifierWatcher`.
const CALL_TIMEOUT: Duration = Duration::from_secs(2);

const ROOT_INTROSPECTION: &str =
    r#"<node><node name="StatusNotifierItem"/><node name="MenuBar"/></node>"#;

const ITEM_INTROSPECTION: &str = r#"<node>
  <interface name="org.kde.StatusNotifierItem">
    <property name="Category" type="s" access="read"/>
    <property name="Id" type="s" access="read"/>
    <property name="Title" type="s" access="read"/>
    <property name="Status" type="s" access="read"/>
    <property name="WindowId" type="u" access="read"/>
    <property name="IconName" type="s" access="read"/>
    <property name="IconThemePath" type="s" access="read"/>
    <property name="IconPixmap" type="a(iiay)" access="read"/>
    <property name="AttentionIconName" type="s" access="read"/>
    <property name="AttentionIconPixmap" type="a(iiay)" access="read"/>
    <property name="ToolTip" type="(sa(iiay)ss)" access="read"/>
    <property name="Menu" type="o" access="read"/>
    <property name="ItemIsMenu" type="b" access="read"/>
    <method name="ContextMenu">
      <arg name="x" type="i" direction="in"/>
      <arg name="y" type="i" direction="in"/>
    </method>
    <method name="Activate">
      <arg name="x" type="i" direction="in"/>
      <arg name="y" type="i" direction="in"/>
    </method>
    <method name="SecondaryActivate">
      <arg name="x" type="i" direction="in"/>
      <arg name="y" type="i" direction="in"/>
    </method>
    <method name="Scroll">
      <arg name="delta" type="i" direction="in"/>
      <arg name="orientation" type="s" direction="in"/>
    </method>
    <method name="ProvideXdgActivationToken">
      <arg name="token" type="s" direction="in"/>
    </method>
    <signal name="NewTitle"/>
    <signal name="NewIcon"/>
    <signal name="NewAttentionIcon"/>
    <signal name="NewToolTip"/>
    <signal name="NewStatus"><arg type="s"/></signal>
  </interface>
</node>"#;

const MENU_INTROSPECTION: &str = r#"<node>
  <interface name="com.canonical.dbusmenu">
    <property name="Version" type="u" access="read"/>
    <property name="Status" type="s" access="read"/>
    <property name="TextDirection" type="s" access="read"/>
    <property name="IconThemePath" type="as" access="read"/>
    <method name="GetLayout">
      <arg name="parentId" type="i" direction="in"/>
      <arg name="recursionDepth" type="i" direction="in"/>
      <arg name="propertyNames" type="as" direction="in"/>
      <arg name="revision" type="u" direction="out"/>
      <arg name="layout" type="(ia{sv}av)" direction="out"/>
    </method>
    <method name="GetGroupProperties">
      <arg name="ids" type="ai" direction="in"/>
      <arg name="propertyNames" type="as" direction="in"/>
      <arg name="properties" type="a(ia{sv})" direction="out"/>
    </method>
    <method name="GetProperty">
      <arg name="id" type="i" direction="in"/>
      <arg name="name" type="s" direction="in"/>
      <arg name="value" type="v" direction="out"/>
    </method>
    <method name="Event">
      <arg name="id" type="i" direction="in"/>
      <arg name="eventId" type="s" direction="in"/>
      <arg name="data" type="v" direction="in"/>
      <arg name="timestamp" type="u" direction="in"/>
    </method>
    <method name="AboutToShow">
      <arg name="id" type="i" direction="in"/>
      <arg name="needUpdate" type="b" direction="out"/>
    </method>
    <signal name="LayoutUpdated">
      <arg name="revision" type="u"/>
      <arg name="parent" type="i"/>
    </signal>
  </interface>
</node>"#;

const ITEM_PROPERTY_NAMES: &[&str] = &[
    "Category",
    "Id",
    "Title",
    "Status",
    "WindowId",
    "IconName",
    "IconThemePath",
    "IconPixmap",
    "AttentionIconName",
    "AttentionIconPixmap",
    "ToolTip",
    "Menu",
    "ItemIsMenu",
];

pub(super) async fn serve(weak: Weak<Inner>) -> zbus::Result<()> {
    let connection = zbus::connection::Builder::session()
        .method_timeout(CALL_TIMEOUT)
        .build()
        .await?;
    let mut calls = MessageStream::from(&connection);
    let (outbox, sending) = Outbox::sending(&connection);
    meridian_loop::spawn(sending);
    if let Some(inner) = weak.upgrade() {
        inner.state.borrow_mut().outbox = Some(outbox.clone());
    } else {
        return Ok(());
    }

    let watcher_conn = connection.clone();
    let _watcher = meridian_loop::Task::start(async move {
        if let Ok(owners) = bus::owners(&watcher_conn, WATCHER_BUS).await {
            let mut owners = std::pin::pin!(owners);
            while let Some(owner) = owners.next().await {
                if owner.is_some() {
                    let _ = watcher_conn
                        .call_method(
                            Some(WATCHER_BUS),
                            WATCHER_PATH,
                            Some(WATCHER_IFACE),
                            "RegisterStatusNotifierItem",
                            &(ITEM_PATH,),
                        )
                        .await;
                }
            }
        }
    });

    while let Some(call) = calls.next().await {
        let Ok(call) = call else {
            continue;
        };
        if call.message_type() != zbus::message::Type::MethodCall {
            continue;
        }
        let Some(inner) = weak.upgrade() else {
            return Ok(());
        };
        let answer = dispatch_call(&call, &mut inner.state.borrow_mut());
        outbox.reply(&call, answer);
    }
    Ok(())
}

pub(super) fn dispatch_call(
    call: &zbus::Message,
    state: &mut State,
) -> Result<Return, bus::Refusal> {
    let header = call.header();
    let path = header.path().map_or("", |p| p.as_str());
    let interface = header.interface().map_or("", |i| i.as_str());
    let member = header.member().map_or("", |m| m.as_str());
    match path {
        "/" => match interface {
            bus::PEER => bus::peer(member),
            bus::INTROSPECTABLE if member == "Introspect" => {
                Ok(Return::with((ROOT_INTROSPECTION,)))
            }
            _ => Err((
                bus::error::UNKNOWN_OBJECT,
                format!("no tray object at {path}"),
            )),
        },
        ITEM_PATH => item_answer(call, state),
        MENU_PATH => menu_answer(call, state),
        _ => Err((
            bus::error::UNKNOWN_OBJECT,
            format!("no tray object at {path}"),
        )),
    }
}

pub(super) fn item_property(spec: &TraySpec, name: &str) -> Option<OwnedVariant> {
    let val = match name {
        "Category" => Variant::from(spec.category.as_str()).try_into().ok()?,
        "Id" => Variant::from(spec.id.as_str()).try_into().ok()?,
        "Title" => Variant::from(spec.title.as_str()).try_into().ok()?,
        "Status" => Variant::from(spec.status.as_str()).try_into().ok()?,
        "WindowId" => Variant::from(0_u32).try_into().ok()?,
        "IconName" => Variant::from(spec.icon_name.as_str()).try_into().ok()?,
        "IconThemePath" => Variant::from(spec.icon_theme_path.as_str())
            .try_into()
            .ok()?,
        "IconPixmap" => {
            let pixmaps: Vec<(i32, i32, Vec<u8>)> =
                spec.icon_pixmap.iter().map(TrayPixmap::as_wire).collect();
            Variant::from(pixmaps).try_into().ok()?
        }
        "AttentionIconName" => Variant::from(spec.attention_icon_name.as_str())
            .try_into()
            .ok()?,
        "AttentionIconPixmap" => {
            let pixmaps: Vec<(i32, i32, Vec<u8>)> = spec
                .attention_icon_pixmap
                .iter()
                .map(TrayPixmap::as_wire)
                .collect();
            Variant::from(pixmaps).try_into().ok()?
        }
        "ToolTip" => Variant::from(spec.tooltip.as_wire()).try_into().ok()?,
        "Menu" => {
            let path = if spec.menu.is_empty() { "/" } else { MENU_PATH };
            let obj = OwnedObjectPath::try_from(path).ok()?;
            Variant::from(obj).try_into().ok()?
        }
        "ItemIsMenu" => Variant::from(spec.item_is_menu).try_into().ok()?,
        _ => return None,
    };
    Some(val)
}

fn item_answer(call: &zbus::Message, state: &mut State) -> Result<Return, bus::Refusal> {
    let header = call.header();
    let member = header.member().map_or("", |m| m.as_str());
    let interface = header.interface().map_or("", |i| i.as_str());
    if interface == bus::PROPERTIES {
        return match member {
            "Get" => {
                let (iface, name) = bus::args::<(String, String)>(call)?;
                if !iface.is_empty() && iface != ITEM_IFACE {
                    return Err((
                        bus::error::UNKNOWN_INTERFACE,
                        format!("no interface {iface}"),
                    ));
                }
                item_property(&state.spec, &name)
                    .map(|val| Return::with((val,)))
                    .ok_or((bus::error::UNKNOWN_PROPERTY, format!("no property {name}")))
            }
            "GetAll" => {
                let (iface,) = bus::args::<(String,)>(call)?;
                if !iface.is_empty() && iface != ITEM_IFACE {
                    return Err((
                        bus::error::UNKNOWN_INTERFACE,
                        format!("no interface {iface}"),
                    ));
                }
                let mut map: HashMap<String, OwnedVariant> = HashMap::new();
                for &name in ITEM_PROPERTY_NAMES {
                    if let Some(val) = item_property(&state.spec, name) {
                        map.insert(name.to_owned(), val);
                    }
                }
                Ok(Return::with((map,)))
            }
            _ => Err((
                bus::error::ACCESS_DENIED,
                "tray properties are read only".to_owned(),
            )),
        };
    }
    if let Some(answer) = bus::standard(call, ITEM_PATH, ITEM_INTROSPECTION) {
        return answer;
    }
    match member {
        "ProvideXdgActivationToken" => {
            let (token,) = bus::args::<(String,)>(call)?;
            state.activation_token = (!token.is_empty()).then_some(token);
            Ok(Return::empty())
        }
        "Activate" => {
            let _ = bus::args::<(i32, i32)>(call)?;
            let activation_token = state.take_token();
            state.emit_event(TrayEvent::Activate { activation_token });
            Ok(Return::empty())
        }
        "SecondaryActivate" => {
            let _ = bus::args::<(i32, i32)>(call)?;
            let activation_token = state.take_token();
            state.emit_event(TrayEvent::SecondaryActivate { activation_token });
            Ok(Return::empty())
        }
        "ContextMenu" => {
            let _ = bus::args::<(i32, i32)>(call)?;
            Ok(Return::empty())
        }
        "Scroll" => {
            let (delta, orientation) = bus::args::<(i32, String)>(call)?;
            state.emit_event(TrayEvent::Scroll { delta, orientation });
            Ok(Return::empty())
        }
        other => Err((bus::error::UNKNOWN_METHOD, format!("no method {other}"))),
    }
}

fn menu_property(spec: &TraySpec, name: &str) -> Option<OwnedVariant> {
    let val = match name {
        "Version" => Variant::from(3_u32).try_into().ok()?,
        "Status" => Variant::from("normal").try_into().ok()?,
        "TextDirection" => Variant::from("ltr").try_into().ok()?,
        "IconThemePath" => {
            let paths: Vec<String> = if spec.icon_theme_path.is_empty() {
                Vec::new()
            } else {
                vec![spec.icon_theme_path.clone()]
            };
            Variant::from(paths).try_into().ok()?
        }
        _ => return None,
    };
    Some(val)
}

fn menu_answer(call: &zbus::Message, state: &mut State) -> Result<Return, bus::Refusal> {
    let header = call.header();
    let member = header.member().map_or("", |m| m.as_str());
    let interface = header.interface().map_or("", |i| i.as_str());
    if interface == bus::PROPERTIES {
        return match member {
            "Get" => {
                let (iface, name) = bus::args::<(String, String)>(call)?;
                if !iface.is_empty() && iface != MENU_IFACE {
                    return Err((
                        bus::error::UNKNOWN_INTERFACE,
                        format!("no interface {iface}"),
                    ));
                }
                menu_property(&state.spec, &name)
                    .map(|val| Return::with((val,)))
                    .ok_or((bus::error::UNKNOWN_PROPERTY, format!("no property {name}")))
            }
            "GetAll" => {
                let (iface,) = bus::args::<(String,)>(call)?;
                if !iface.is_empty() && iface != MENU_IFACE {
                    return Err((
                        bus::error::UNKNOWN_INTERFACE,
                        format!("no interface {iface}"),
                    ));
                }
                let mut map: HashMap<String, OwnedVariant> = HashMap::new();
                for name in ["Version", "Status", "TextDirection", "IconThemePath"] {
                    if let Some(val) = menu_property(&state.spec, name) {
                        map.insert(name.to_owned(), val);
                    }
                }
                Ok(Return::with((map,)))
            }
            _ => Err((
                bus::error::ACCESS_DENIED,
                "menu properties are read only".to_owned(),
            )),
        };
    }
    if let Some(answer) = bus::standard(call, MENU_PATH, MENU_INTROSPECTION) {
        return answer;
    }
    match member {
        "AboutToShow" => {
            let _ = bus::args::<(i32,)>(call)?;
            Ok(Return::with((false,)))
        }
        "GetLayout" => {
            let (parent_id, depth, props) = bus::args::<(i32, i32, Vec<String>)>(call)?;
            let layout = state.menu.layout_of(parent_id, depth, &props);
            Ok(Return::with(layout))
        }
        "GetGroupProperties" => {
            let (ids, props) = bus::args::<(Vec<i32>, Vec<String>)>(call)?;
            let group = state.menu.group_properties(&ids, &props);
            Ok(Return::with((group,)))
        }
        "GetProperty" => {
            let (id, name) = bus::args::<(i32, String)>(call)?;
            state
                .menu
                .property(id, &name)
                .map(|val| Return::with((val,)))
                .ok_or((
                    bus::error::UNKNOWN_PROPERTY,
                    format!("no menu property {name} on {id}"),
                ))
        }
        "Event" => {
            let (id, event_id, _data, _timestamp) =
                bus::args::<(i32, String, OwnedVariant, u32)>(call)?;
            if event_id == "clicked"
                && let Some(action) = state.menu.actions.get(&id).cloned()
            {
                let activation_token = state.take_token();
                state.emit_event(TrayEvent::MenuItem {
                    id: action,
                    activation_token,
                });
            }
            Ok(Return::empty())
        }
        other => Err((bus::error::UNKNOWN_METHOD, format!("no method {other}"))),
    }
}
