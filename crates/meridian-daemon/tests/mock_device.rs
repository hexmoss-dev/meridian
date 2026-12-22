//! Exports a mock `PipeWire:Interface:Device` into an isolated PipeWire session
//! so integration tests exercise real `libpipewire` device enumeration, profile
//! switching, and hardware route volume writes.

#![expect(
    unsafe_code,
    reason = "exports a mock spa_device through libpipewire for integration testing"
)]
#![expect(
    clippy::unwrap_used,
    reason = "test fixture fails the test by panicking"
)]

use std::{
    ffi::{c_int, c_void},
    mem::MaybeUninit,
    os::{fd::OwnedFd, unix::net::UnixStream},
    path::Path,
    ptr,
    sync::{Arc, Mutex, Once, mpsc},
    thread,
    time::Duration,
};

use meridian_pipewire::{object_of, property, serialized};
use pipewire::{
    context::ContextRc,
    main_loop::MainLoopRc,
    properties::properties,
    spa::{
        pod::{Object, Pod, Value, ValueArray},
        sys as spa,
        utils::Id,
    },
    sys as pw,
};

static PW_INIT: Once = Once::new();

#[derive(Debug, Clone, PartialEq)]
pub struct RouteWrite {
    pub channels: Vec<f32>,
    pub muted: bool,
    pub save: bool,
}

pub struct MockDevice {
    stop: pipewire::channel::Sender<()>,
    thread: Option<thread::JoinHandle<()>>,
    device_id: u32,
    route_writes: Arc<Mutex<Vec<RouteWrite>>>,
    profile_writes: Arc<Mutex<Vec<i32>>>,
}

impl MockDevice {
    pub fn start(socket_path: &Path) -> Self {
        PW_INIT.call_once(pipewire::init);
        let route_writes = Arc::new(Mutex::new(Vec::new()));
        let profile_writes = Arc::new(Mutex::new(Vec::new()));
        let (stop, stop_rx) = pipewire::channel::channel();
        let (id_tx, id_rx) = mpsc::channel();
        let path = socket_path.to_owned();
        let routes_ref = Arc::clone(&route_writes);
        let profiles_ref = Arc::clone(&profile_writes);

        let thread = thread::spawn(move || {
            run_device_thread(&path, stop_rx, id_tx, routes_ref, profiles_ref);
        });

        let device_id = id_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("mock device bound to PipeWire");

        Self {
            stop,
            thread: Some(thread),
            device_id,
            route_writes,
            profile_writes,
        }
    }

    pub fn device_id(&self) -> u32 {
        self.device_id
    }

    pub fn route_writes(&self) -> Vec<RouteWrite> {
        self.route_writes.lock().unwrap().clone()
    }

    pub fn profile_writes(&self) -> Vec<i32> {
        self.profile_writes.lock().unwrap().clone()
    }
}

impl Drop for MockDevice {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[repr(C)]
struct MockSpaDevice {
    device: spa::spa_device,
    hooks: spa::spa_hook_list,
    active_profile: i32,
    route_volumes: Vec<f32>,
    muted: bool,
    profile_serial: u32,
    route_serial: u32,
    route_writes: Arc<Mutex<Vec<RouteWrite>>>,
    profile_writes: Arc<Mutex<Vec<i32>>>,
}

static DEVICE_METHODS: spa::spa_device_methods = spa::spa_device_methods {
    version: spa::SPA_VERSION_DEVICE_METHODS,
    add_listener: Some(device_add_listener),
    sync: Some(device_sync),
    enum_params: Some(device_enum_params),
    set_param: Some(device_set_param),
};

static PROXY_EVENTS: pw::pw_proxy_events = pw::pw_proxy_events {
    version: pw::PW_VERSION_PROXY_EVENTS,
    destroy: None,
    bound: Some(proxy_bound),
    removed: None,
    done: None,
    error: None,
    bound_props: None,
};

fn run_device_thread(
    socket_path: &Path,
    stop_rx: pipewire::channel::Receiver<()>,
    id_tx: mpsc::Sender<u32>,
    route_writes: Arc<Mutex<Vec<RouteWrite>>>,
    profile_writes: Arc<Mutex<Vec<i32>>>,
) {
    let mainloop = MainLoopRc::new(None).expect("PipeWire main loop");
    let context = ContextRc::new(&mainloop, None).expect("PipeWire context");
    let stream = UnixStream::connect(socket_path).expect("PipeWire socket connects");
    let core = context
        .connect_fd(OwnedFd::from(stream), None)
        .expect("PipeWire core connects");

    let stop = stop_rx.attach(mainloop.loop_(), {
        let mainloop = mainloop.clone();
        move |()| mainloop.quit()
    });

    let mut boxed = Box::new(MockSpaDevice {
        device: spa::spa_device {
            iface: spa::spa_interface {
                type_: c"Spa:Pointer:Interface:Device".as_ptr(),
                version: spa::SPA_VERSION_DEVICE,
                cb: spa::spa_callbacks {
                    funcs: (&raw const DEVICE_METHODS).cast(),
                    data: ptr::null_mut(),
                },
            },
        },
        hooks: spa::spa_hook_list {
            list: spa::spa_list {
                next: ptr::null_mut(),
                prev: ptr::null_mut(),
            },
        },
        active_profile: 1,
        // 0.33 on the cubic volume scale (0.33^3 ~= 0.036169).
        route_volumes: vec![0.036_169, 0.036_169],
        muted: false,
        profile_serial: 0,
        route_serial: 0,
        route_writes,
        profile_writes,
    });

    let raw_device: *mut MockSpaDevice = &raw mut *boxed;
    boxed.device.iface.cb.data = raw_device.cast();
    let list_ptr = &raw mut boxed.hooks.list;
    boxed.hooks.list.next = list_ptr;
    boxed.hooks.list.prev = list_ptr;

    let props = properties! {
        "media.class" => "Audio/Device",
        "device.name" => "mock_audio_card",
        "device.description" => "Mock Headset",
        "device.api" => "mock",
        "device.nick" => "Mock Headset",
    };

    // SAFETY: `core` is live, `props.dict()` is valid for the duration of the call, and
    // `raw_device` points to a pinned `MockSpaDevice` that outlives the exported proxy.
    let proxy = unsafe {
        pw::pw_core_export(
            core.as_raw_ptr(),
            c"Spa:Pointer:Interface:Device".as_ptr(),
            props.dict().as_raw_ptr(),
            raw_device.cast(),
            0,
        )
    };
    assert!(!proxy.is_null(), "pw_core_export returned null");

    let mut bound_tx = Some(id_tx);
    let mut proxy_hook = MaybeUninit::<spa::spa_hook>::zeroed();
    // SAFETY: `proxy`, `proxy_hook`, `PROXY_EVENTS`, and `bound_tx` all remain alive until
    // `pw_proxy_destroy` runs after `mainloop.run()` exits.
    unsafe {
        pw::pw_proxy_add_listener(
            proxy,
            proxy_hook.as_mut_ptr(),
            &raw const PROXY_EVENTS,
            (&raw mut bound_tx).cast(),
        );
    }

    mainloop.run();

    // Destroy the proxy and disconnect PipeWire before dropping `boxed` so
    // libpipewire-module-client-device detaches its spa_hook while `boxed` is live.
    // SAFETY: `proxy` was created by `pw_core_export` above and has not been destroyed.
    unsafe {
        pw::pw_proxy_destroy(proxy);
    }
    drop(core);
    drop(context);
    drop(stop);
    drop(mainloop);
    drop(boxed);
}

unsafe extern "C" fn proxy_bound(data: *mut c_void, global_id: u32) {
    // SAFETY: `data` points to `bound_tx` in `run_device_thread`, which outlives the proxy.
    let tx = unsafe { &mut *data.cast::<Option<mpsc::Sender<u32>>>() };
    if let Some(tx) = tx.take() {
        let _ = tx.send(global_id);
    }
}

fn param_info(id: u32, flags: u32) -> spa::spa_param_info {
    spa::spa_param_info {
        id,
        flags,
        user: 0,
        seq: 0,
        padding: [0; 4],
    }
}

unsafe fn emit_info(state: *mut MockSpaDevice) {
    // SAFETY: `state` is a live `MockSpaDevice` accessed solely on the PipeWire thread.
    let (profile_serial, route_serial) =
        unsafe { ((*state).profile_serial, (*state).route_serial) };
    let mut params = [
        param_info(spa::SPA_PARAM_EnumProfile, spa::SPA_PARAM_INFO_READ),
        param_info(
            spa::SPA_PARAM_Profile,
            spa::SPA_PARAM_INFO_READWRITE | profile_serial,
        ),
        param_info(
            spa::SPA_PARAM_Route,
            spa::SPA_PARAM_INFO_READWRITE | route_serial,
        ),
    ];
    let info = spa::spa_device_info {
        version: spa::SPA_VERSION_DEVICE_INFO,
        change_mask: u64::from(spa::SPA_DEVICE_CHANGE_MASK_PARAMS),
        flags: 0,
        props: ptr::null(),
        params: params.as_mut_ptr(),
        n_params: params.len() as u32,
    };
    // SAFETY: `hooks.list` only holds caller-registered `spa_hook` entries whose `link`
    // field sits at offset 0.
    unsafe {
        let list = &raw mut (*state).hooks.list;
        let mut node = (*list).next;
        while node != list {
            let next = (*node).next;
            let hook = node.cast::<spa::spa_hook>();
            let events = (*hook).cb.funcs.cast::<spa::spa_device_events>();
            if !events.is_null()
                && let Some(info_fn) = (*events).info
            {
                info_fn((*hook).cb.data, &raw const info);
            }
            node = next;
        }
    }
}

unsafe fn emit_result(
    state: *mut MockSpaDevice,
    seq: c_int,
    res: c_int,
    result_type: u32,
    result: *const c_void,
) {
    // SAFETY: `hooks.list` only holds active `spa_hook` entries whose `link` is at offset 0.
    unsafe {
        let list = &raw mut (*state).hooks.list;
        let mut node = (*list).next;
        while node != list {
            let next = (*node).next;
            let hook = node.cast::<spa::spa_hook>();
            let events = (*hook).cb.funcs.cast::<spa::spa_device_events>();
            if !events.is_null()
                && let Some(result_fn) = (*events).result
            {
                result_fn((*hook).cb.data, seq, res, result_type, result);
            }
            node = next;
        }
    }
}

unsafe extern "C" fn device_add_listener(
    object: *mut c_void,
    listener: *mut spa::spa_hook,
    events: *const spa::spa_device_events,
    data: *mut c_void,
) -> c_int {
    let state = object.cast::<MockSpaDevice>();
    // SAFETY: `object` is `MockSpaDevice`, `listener` is caller-owned hook storage.
    unsafe {
        (*listener).cb = spa::spa_callbacks {
            funcs: events.cast(),
            data,
        };
        (*listener).removed = None;
        (*listener).priv_ = ptr::null_mut();
        let list = &raw mut (*state).hooks.list;
        let prev = (*list).prev;
        (*listener).link.prev = prev;
        (*listener).link.next = list;
        (*prev).next = &raw mut (*listener).link;
        (*list).prev = &raw mut (*listener).link;
        emit_info(state);
    }
    0
}

unsafe extern "C" fn device_sync(object: *mut c_void, seq: c_int) -> c_int {
    let state = object.cast::<MockSpaDevice>();
    // SAFETY: `object` is a live `MockSpaDevice`.
    unsafe {
        emit_result(state, seq, 0, 0, ptr::null());
    }
    0
}

fn pod_words(object: Object) -> Vec<u64> {
    let bytes = serialized(&Value::Object(object)).expect("pod serialized");
    let mut words = vec![0_u64; bytes.len().div_ceil(8)];
    // SAFETY: `words` allocates at least `bytes.len()` bytes of initialized memory.
    unsafe {
        ptr::copy_nonoverlapping(bytes.as_ptr(), words.as_mut_ptr().cast::<u8>(), bytes.len());
    }
    words
}

fn enum_profile_objects() -> Vec<Object> {
    let make = |index: i32, name: &str, description: &str, priority: i32| Object {
        type_: spa::SPA_TYPE_OBJECT_ParamProfile,
        id: spa::SPA_PARAM_EnumProfile,
        properties: vec![
            property(spa::SPA_PARAM_PROFILE_index, Value::Int(index)),
            property(spa::SPA_PARAM_PROFILE_name, Value::String(name.to_owned())),
            property(
                spa::SPA_PARAM_PROFILE_description,
                Value::String(description.to_owned()),
            ),
            property(spa::SPA_PARAM_PROFILE_priority, Value::Int(priority)),
            property(
                spa::SPA_PARAM_PROFILE_available,
                Value::Id(Id(spa::SPA_PARAM_AVAILABILITY_yes)),
            ),
        ],
    };
    vec![
        make(1, "a2dp-sink-aac", "A2DP Sink", 1000),
        make(2, "headset-head-unit", "Headset Head Unit", 500),
    ]
}

fn current_profile_object(index: i32) -> Object {
    Object {
        type_: spa::SPA_TYPE_OBJECT_ParamProfile,
        id: spa::SPA_PARAM_Profile,
        properties: vec![property(spa::SPA_PARAM_PROFILE_index, Value::Int(index))],
    }
}

fn current_route_object(muted: bool, volumes: &[f32]) -> Object {
    let props = Object {
        type_: spa::SPA_TYPE_OBJECT_Props,
        id: spa::SPA_PARAM_Props,
        properties: vec![
            property(spa::SPA_PROP_mute, Value::Bool(muted)),
            property(
                spa::SPA_PROP_channelVolumes,
                Value::ValueArray(ValueArray::Float(volumes.to_vec())),
            ),
        ],
    };
    Object {
        type_: spa::SPA_TYPE_OBJECT_ParamRoute,
        id: spa::SPA_PARAM_Route,
        properties: vec![
            property(spa::SPA_PARAM_ROUTE_index, Value::Int(0)),
            property(spa::SPA_PARAM_ROUTE_device, Value::Int(0)),
            property(spa::SPA_PARAM_ROUTE_props, Value::Object(props)),
        ],
    }
}

unsafe extern "C" fn device_enum_params(
    object: *mut c_void,
    seq: c_int,
    id: u32,
    start: u32,
    max: u32,
    _filter: *const spa::spa_pod,
) -> c_int {
    let state = object.cast::<MockSpaDevice>();
    // SAFETY: `object` is a live `MockSpaDevice` invoked on the PipeWire main loop thread.
    let items: Vec<Object> = unsafe {
        match id {
            spa::SPA_PARAM_EnumProfile => enum_profile_objects(),
            spa::SPA_PARAM_Profile => vec![current_profile_object((*state).active_profile)],
            spa::SPA_PARAM_Route => vec![current_route_object(
                (*state).muted,
                &(*state).route_volumes,
            )],
            _ => return 0,
        }
    };

    let mut emitted = 0_u32;
    for (idx, item) in items.into_iter().enumerate() {
        let index = idx as u32;
        if index < start {
            continue;
        }
        if emitted >= max {
            break;
        }
        let mut words = pod_words(item);
        let result = spa::spa_result_device_params {
            id,
            index,
            next: index + 1,
            param: words.as_mut_ptr().cast(),
        };
        // SAFETY: `result` and its aligned pod buffer stay alive for the synchronous callback.
        unsafe {
            emit_result(
                state,
                seq,
                0,
                spa::SPA_RESULT_TYPE_DEVICE_PARAMS,
                (&raw const result).cast(),
            );
        }
        emitted += 1;
    }
    0
}

unsafe extern "C" fn device_set_param(
    object: *mut c_void,
    id: u32,
    _flags: u32,
    param: *const spa::spa_pod,
) -> c_int {
    if param.is_null() {
        return 0;
    }
    let state = object.cast::<MockSpaDevice>();
    // SAFETY: `param` is a valid non-null SPA pod passed by PipeWire.
    let Some(parsed) = object_of(Some(unsafe { Pod::from_raw(param) })) else {
        return 0;
    };
    // SAFETY: `object` is a live `MockSpaDevice` accessed solely on the PipeWire thread.
    unsafe {
        match id {
            spa::SPA_PARAM_Route => {
                let mut save = false;
                for prop in &parsed.properties {
                    match (prop.key, &prop.value) {
                        (spa::SPA_PARAM_ROUTE_save, Value::Bool(value)) => save = *value,
                        (spa::SPA_PARAM_ROUTE_props, Value::Object(props)) => {
                            for inner in &props.properties {
                                match (inner.key, &inner.value) {
                                    (spa::SPA_PROP_mute, Value::Bool(muted)) => {
                                        (*state).muted = *muted;
                                    }
                                    (
                                        spa::SPA_PROP_channelVolumes,
                                        Value::ValueArray(ValueArray::Float(vols)),
                                    ) => {
                                        (*state).route_volumes.clone_from(vols);
                                    }
                                    _ => {}
                                }
                            }
                        }
                        _ => {}
                    }
                }
                (*state).route_writes.lock().unwrap().push(RouteWrite {
                    channels: (*state).route_volumes.clone(),
                    muted: (*state).muted,
                    save,
                });
                (*state).route_serial ^= spa::SPA_PARAM_INFO_SERIAL;
                emit_info(state);
            }
            spa::SPA_PARAM_Profile => {
                for prop in &parsed.properties {
                    if prop.key == spa::SPA_PARAM_PROFILE_index
                        && let Value::Int(index) = prop.value
                    {
                        (*state).active_profile = index;
                        (*state).profile_writes.lock().unwrap().push(index);
                        (*state).profile_serial ^= spa::SPA_PARAM_INFO_SERIAL;
                        (*state).route_serial ^= spa::SPA_PARAM_INFO_SERIAL;
                        emit_info(state);
                    }
                }
            }
            _ => {}
        }
    }
    0
}
