//! PipeWire audio device and camera node enumeration.

use std::{cell::RefCell, os::fd::OwnedFd, rc::Rc, sync::mpsc, thread, time::Duration};

use pipewire::{
    context::ContextRc,
    main_loop::MainLoopRc,
    metadata::{Metadata, MetadataListener},
    types::ObjectType,
};

use crate::PipeWireError;

/// Bounded wait for each PipeWire registry enumeration sync roundtrip.
const SYNC_TIMEOUT: Duration = Duration::from_millis(800);
/// Bounded wait for the PipeWire registry enumeration thread.
const ENUM_TIMEOUT: Duration = Duration::from_secs(2);

/// Direction of an audio endpoint device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AudioDeviceKind {
    Input,
    Output,
}

/// An audio input or output node advertised by PipeWire.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioDevice {
    pub id: u32,
    pub serial: String,
    pub name: String,
    pub description: String,
    pub kind: AudioDeviceKind,
    pub is_default: bool,
}

/// A camera (`Video/Source`) node advertised by PipeWire.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CameraDevice {
    pub id: u32,
    pub serial: String,
    pub name: String,
    pub description: String,
}

/// Lists available PipeWire audio input and output devices, marking current defaults.
///
/// # Errors
/// When connecting to PipeWire fails or the enumeration thread cannot start.
pub fn list_audio_devices() -> Result<Vec<AudioDevice>, PipeWireError> {
    let (tx, rx) = mpsc::channel();
    let handle = thread::Builder::new()
        .name("meridian-pw-enum-audio".to_owned())
        .spawn(move || {
            let _ = tx.send(enumerate_audio_inner());
        })?;
    let result = rx
        .recv_timeout(ENUM_TIMEOUT)
        .map_err(|_| PipeWireError::Timeout)?;
    let _ = handle.join();
    result
}

/// Lists available PipeWire camera (`Video/Source`) nodes.
///
/// When `portal_fd` is provided (from `org.freedesktop.portal.Camera::OpenPipeWireRemote`),
/// enumerates over that portal connection; otherwise connects to the default PipeWire daemon.
///
/// # Errors
/// When connecting to PipeWire fails or the enumeration thread cannot start.
pub fn list_cameras(portal_fd: Option<OwnedFd>) -> Result<Vec<CameraDevice>, PipeWireError> {
    let (tx, rx) = mpsc::channel();
    let handle = thread::Builder::new()
        .name("meridian-pw-enum-cam".to_owned())
        .spawn(move || {
            let _ = tx.send(enumerate_cameras_inner(portal_fd));
        })?;
    let result = rx
        .recv_timeout(ENUM_TIMEOUT)
        .map_err(|_| PipeWireError::Timeout)?;
    let _ = handle.join();
    result
}

#[derive(Default)]
struct AudioEnumState {
    devices: Vec<AudioDevice>,
    default_sink: Option<String>,
    default_source: Option<String>,
    meta_handles: Vec<(Metadata, MetadataListener)>,
}

fn handle_audio_global(
    registry: &pipewire::registry::RegistryRc,
    global: &pipewire::registry::GlobalObject<&pipewire::spa::utils::dict::DictRef>,
    state: &Rc<RefCell<AudioEnumState>>,
) {
    let Some(props) = global.props else {
        return;
    };
    if global.type_ == ObjectType::Metadata
        && props.get("metadata.name") == Some("default")
        && let Ok(meta) = registry.bind::<Metadata, _>(global)
    {
        let meta_state = Rc::clone(state);
        let listener = meta
            .add_listener_local()
            .property(move |_subject, key, _ty, value| {
                let Some(value) = value else { return 0 };
                if let Some(name) = parse_default_node_name(value) {
                    let mut guard = meta_state.borrow_mut();
                    match key {
                        Some("default.audio.sink") => guard.default_sink = Some(name),
                        Some("default.audio.source") => guard.default_source = Some(name),
                        _ => {}
                    }
                }
                0
            })
            .register();
        state.borrow_mut().meta_handles.push((meta, listener));
        return;
    }
    if global.type_ != ObjectType::Node {
        return;
    }
    let kind = match props.get("media.class") {
        Some("Audio/Source" | "Audio/Source/Virtual") => AudioDeviceKind::Input,
        Some("Audio/Sink" | "Audio/Sink/Virtual") => AudioDeviceKind::Output,
        _ => return,
    };
    let Some(name) = props.get("node.name") else {
        return;
    };
    if name.starts_with("meridian-aec-") {
        return;
    }
    let description = props
        .get("node.description")
        .or_else(|| props.get("node.nick"))
        .unwrap_or(name)
        .to_owned();
    let serial = props
        .get("object.serial")
        .map_or_else(|| global.id.to_string(), str::to_owned);
    state.borrow_mut().devices.push(AudioDevice {
        id: global.id,
        serial,
        name: name.to_owned(),
        description,
        kind,
        is_default: false,
    });
}

fn enumerate_audio_inner() -> Result<Vec<AudioDevice>, PipeWireError> {
    pipewire::init();
    let main_loop = MainLoopRc::new(None)?;
    let context = ContextRc::new(&main_loop, None)?;
    let core = context.connect_rc(None)?;
    let registry = core.get_registry_rc()?;

    let state = Rc::new(RefCell::new(AudioEnumState::default()));
    let state_reg = Rc::clone(&state);
    let reg_for_bind = registry.clone();

    let _reg_listener = registry
        .add_listener_local()
        .global(move |global| handle_audio_global(&reg_for_bind, global, &state_reg))
        .register();

    // Two sync roundtrips: the first discovers Registry globals (including
    // `default` Metadata), the second drains Metadata property events.
    crate::round_trip(&main_loop, &core, SYNC_TIMEOUT)?;
    crate::round_trip(&main_loop, &core, SYNC_TIMEOUT)?;

    let mut guard = state.borrow_mut();
    guard.meta_handles.clear();
    let def_sink = guard.default_sink.clone();
    let def_src = guard.default_source.clone();
    let mut out = guard.devices.clone();
    for dev in &mut out {
        dev.is_default = match dev.kind {
            AudioDeviceKind::Output => def_sink.as_deref() == Some(dev.name.as_str()),
            AudioDeviceKind::Input => def_src.as_deref() == Some(dev.name.as_str()),
        };
    }
    out.sort_by(|a, b| {
        b.is_default
            .cmp(&a.is_default)
            .then(a.description.cmp(&b.description))
    });
    Ok(out)
}

fn enumerate_cameras_inner(portal_fd: Option<OwnedFd>) -> Result<Vec<CameraDevice>, PipeWireError> {
    pipewire::init();
    let main_loop = MainLoopRc::new(None)?;
    let context = ContextRc::new(&main_loop, None)?;
    let core = match portal_fd {
        Some(fd) => context.connect_fd_rc(fd, None)?,
        None => context.connect_rc(None)?,
    };
    let registry = core.get_registry_rc()?;

    let cameras: Rc<RefCell<Vec<CameraDevice>>> = Rc::new(RefCell::new(Vec::new()));
    let cams_ref = Rc::clone(&cameras);
    let _reg_listener = registry
        .add_listener_local()
        .global(move |global| {
            if global.type_ != ObjectType::Node {
                return;
            }
            let Some(props) = global.props else {
                return;
            };
            let Some(class) = props.get("media.class") else {
                return;
            };
            if class != "Video/Source" {
                return;
            }
            let Some(name) = props.get("node.name") else {
                return;
            };
            let description = props
                .get("node.description")
                .or_else(|| props.get("node.nick"))
                .unwrap_or(name)
                .to_owned();
            let serial = props
                .get("object.serial")
                .map_or_else(|| global.id.to_string(), str::to_owned);
            cams_ref.borrow_mut().push(CameraDevice {
                id: global.id,
                serial,
                name: name.to_owned(),
                description,
            });
        })
        .register();

    crate::round_trip(&main_loop, &core, SYNC_TIMEOUT)?;

    let mut out = cameras.borrow().clone();
    out.sort_by(|a, b| a.description.cmp(&b.description));
    Ok(out)
}

fn parse_default_node_name(json: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    value.get("name")?.as_str().map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pipewire_default_metadata_json() {
        assert_eq!(
            parse_default_node_name(r#"{"name":"alsa_output.pci-0000_00_1f.3.analog-stereo"}"#),
            Some("alsa_output.pci-0000_00_1f.3.analog-stereo".to_owned())
        );
        assert_eq!(
            parse_default_node_name(r#"{"note":"fake \"name\":\"wrong\"","name":"real-sink"}"#),
            Some("real-sink".to_owned())
        );
        assert_eq!(
            parse_default_node_name(r#"{"name":"alsa_output.\u0073ink"}"#),
            Some("alsa_output.sink".to_owned())
        );
        assert_eq!(parse_default_node_name("{}"), None);
    }
}
