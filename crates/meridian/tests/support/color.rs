//! color-management-v1 as a client sees it: what the compositor supports,
//! and what the output shows.

use std::os::unix::net::UnixStream;

use wayland_client::{
    Connection, Dispatch, DispatchError, QueueHandle, WEnum,
    backend::{WaylandError, protocol::ProtocolError},
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_compositor::WlCompositor, wl_output::WlOutput, wl_registry, wl_surface::WlSurface,
    },
};
use wayland_protocols::wp::color_management::v1::client::{
    wp_color_management_output_v1::WpColorManagementOutputV1,
    wp_color_management_surface_v1::WpColorManagementSurfaceV1,
    wp_color_manager_v1::{self, Feature, Primaries, TransferFunction, WpColorManagerV1},
    wp_image_description_creator_params_v1::WpImageDescriptionCreatorParamsV1,
    wp_image_description_info_v1::{self, WpImageDescriptionInfoV1},
    wp_image_description_v1::{self, Cause, WpImageDescriptionV1},
};

/// CIE 1931 xy chromaticities scaled by 1,000,000: `[red, green, blue, white]`.
pub type Chromaticities = [(i32, i32); 4];

/// What the compositor said it supports, and what it said of the output's
/// image description.
#[derive(Debug, Default)]
pub struct Told {
    pub features: Vec<Feature>,
    pub transfer_functions: Vec<TransferFunction>,
    pub primaries: Vec<Primaries>,
    pub ready: bool,
    pub failed: Option<Cause>,
    pub protocol_error: Option<ProtocolError>,
    pub output_primaries: Option<Primaries>,
    pub output_primaries_xy: Option<Chromaticities>,
    pub output_target_primaries: Option<Chromaticities>,
    pub output_transfer: Option<TransferFunction>,
    /// Minimum times 10000, maximum and reference, in cd/m².
    pub output_luminances: Option<(u32, u32, u32)>,
    /// Target minimum times 10000 and maximum, in cd/m².
    pub output_target_luminance: Option<(u32, u32)>,
    pub done: bool,
}

pub fn ask(stream: UnixStream) -> Told {
    let connection = Connection::from_socket(stream).expect("a connection");
    let (globals, mut queue) = registry_queue_init::<Told>(&connection).expect("the globals");
    let handle = queue.handle();
    let manager: WpColorManagerV1 = globals
        .bind(&handle, 2..=2, ())
        .expect("wp_color_manager_v1");
    let output: WlOutput = globals.bind(&handle, 1..=4, ()).expect("wl_output");
    let mut told = Told::default();
    let description = manager
        .get_output(&output, &handle, ())
        .get_image_description(&handle, ());
    queue.roundtrip(&mut told).expect("an answer");
    assert!(told.ready, "the output's description is not ready");
    description.get_information(&handle, ());
    queue.roundtrip(&mut told).expect("an answer");
    told
}

pub fn reattach_then_duplicate(stream: UnixStream) -> Option<ProtocolError> {
    let connection = Connection::from_socket(stream).expect("a connection");
    let (globals, mut queue) = registry_queue_init::<Told>(&connection).expect("the globals");
    let handle = queue.handle();
    let compositor: WlCompositor = globals.bind(&handle, 1..=6, ()).expect("wl_compositor");
    let manager: WpColorManagerV1 = globals
        .bind(&handle, 1..=2, ())
        .expect("wp_color_manager_v1");
    let surface = compositor.create_surface(&handle, ());
    let mut told = Told::default();
    let first = manager.get_surface(&surface, &handle, ());
    queue.roundtrip(&mut told).expect("first attachment");
    first.destroy();
    queue.roundtrip(&mut told).expect("detached");
    let _second = manager.get_surface(&surface, &handle, ());
    queue.roundtrip(&mut told).expect("re-attach after destroy");
    let _duplicate = manager.get_surface(&surface, &handle, ());
    match queue.roundtrip(&mut told) {
        Err(DispatchError::Backend(WaylandError::Protocol(error))) => Some(error),
        _ => None,
    }
}

pub fn create_with_primaries(
    stream: UnixStream,
    red: (i32, i32),
    green: (i32, i32),
    blue: (i32, i32),
    white: (i32, i32),
) -> Told {
    let connection = Connection::from_socket(stream).expect("a connection");
    let (globals, mut queue) = registry_queue_init::<Told>(&connection).expect("the globals");
    let handle = queue.handle();
    let manager: WpColorManagerV1 = globals
        .bind(&handle, 2..=2, ())
        .expect("wp_color_manager_v1");
    let mut told = Told::default();
    let params = manager.create_parametric_creator(&handle, ());
    params.set_tf_named(TransferFunction::Gamma22);
    params.set_primaries(
        red.0, red.1, green.0, green.1, blue.0, blue.1, white.0, white.1,
    );
    let _description = params.create(&handle, ());
    queue.roundtrip(&mut told).expect("an answer");
    told
}

fn roundtrip_capturing(queue: &mut wayland_client::EventQueue<Told>, told: &mut Told) {
    if let Err(DispatchError::Backend(WaylandError::Protocol(error))) = queue.roundtrip(told) {
        told.protocol_error = Some(error);
    }
}

fn with_manager(
    stream: UnixStream,
    run: impl FnOnce(
        &WpColorManagerV1,
        &QueueHandle<Told>,
        &mut wayland_client::EventQueue<Told>,
        &mut Told,
    ),
) -> Told {
    let connection = Connection::from_socket(stream).expect("a connection");
    let (globals, mut queue) = registry_queue_init::<Told>(&connection).expect("the globals");
    let handle = queue.handle();
    let manager: WpColorManagerV1 = globals
        .bind(&handle, 2..=2, ())
        .expect("wp_color_manager_v1");
    let mut told = Told::default();
    run(&manager, &handle, &mut queue, &mut told);
    told
}

pub fn create_windows_scrgb(stream: UnixStream, request_info: bool) -> Told {
    with_manager(stream, |manager, handle, queue, told| {
        let description = manager.create_windows_scrgb(handle, ());
        roundtrip_capturing(queue, told);
        if told.ready && request_info {
            let _info = description.get_information(handle, ());
            roundtrip_capturing(queue, told);
        }
    })
}

pub fn create_hlg(stream: UnixStream) -> Told {
    with_manager(stream, |manager, handle, queue, told| {
        let params = manager.create_parametric_creator(handle, ());
        params.set_tf_named(TransferFunction::Hlg);
        params.set_primaries_named(Primaries::Bt2020);
        let _description = params.create(handle, ());
        roundtrip_capturing(queue, told);
    })
}

pub fn create_with_mastering_primaries(stream: UnixStream, mastering: Chromaticities) -> Told {
    with_manager(stream, |manager, handle, queue, told| {
        let params = manager.create_parametric_creator(handle, ());
        params.set_tf_named(TransferFunction::Gamma22);
        params.set_primaries_named(Primaries::Bt2020);
        let [red, green, blue, white] = mastering;
        params.set_mastering_display_primaries(
            red.0, red.1, green.0, green.1, blue.0, blue.1, white.0, white.1,
        );
        let _description = params.create(handle, ());
        roundtrip_capturing(queue, told);
    })
}

pub fn create_extended_target_volume(stream: UnixStream) -> Told {
    with_manager(stream, |manager, handle, queue, told| {
        let params = manager.create_parametric_creator(handle, ());
        params.set_tf_named(TransferFunction::ExtLinear);
        params.set_primaries_named(Primaries::Srgb);
        params.set_luminances(0, 80, 203);
        params.set_mastering_display_primaries(
            708_000, 292_000, 170_000, 797_000, 131_000, 46_000, 312_700, 329_000,
        );
        params.set_mastering_luminance(50, 1000);
        params.set_max_cll(1000);
        params.set_max_fall(400);
        let _description = params.create(handle, ());
        roundtrip_capturing(queue, told);
    })
}

impl Dispatch<WpColorManagerV1, ()> for Told {
    fn event(
        told: &mut Self,
        _: &WpColorManagerV1,
        event: wp_color_manager_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wp_color_manager_v1::Event::SupportedFeature {
                feature: WEnum::Value(feature),
            } => told.features.push(feature),
            wp_color_manager_v1::Event::SupportedTfNamed {
                tf: WEnum::Value(tf),
            } => told.transfer_functions.push(tf),
            wp_color_manager_v1::Event::SupportedPrimariesNamed {
                primaries: WEnum::Value(primaries),
            } => told.primaries.push(primaries),
            _ => {}
        }
    }
}

impl Dispatch<WpImageDescriptionV1, ()> for Told {
    fn event(
        told: &mut Self,
        _: &WpImageDescriptionV1,
        event: wp_image_description_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wp_image_description_v1::Event::Ready2 { .. } => told.ready = true,
            wp_image_description_v1::Event::Failed {
                cause: WEnum::Value(cause),
                ..
            } => told.failed = Some(cause),
            _ => {}
        }
    }
}

impl Dispatch<WpImageDescriptionInfoV1, ()> for Told {
    fn event(
        told: &mut Self,
        _: &WpImageDescriptionInfoV1,
        event: wp_image_description_info_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wp_image_description_info_v1::Event::Primaries {
                r_x,
                r_y,
                g_x,
                g_y,
                b_x,
                b_y,
                w_x,
                w_y,
            } => {
                told.output_primaries_xy = Some([(r_x, r_y), (g_x, g_y), (b_x, b_y), (w_x, w_y)]);
            }
            wp_image_description_info_v1::Event::PrimariesNamed {
                primaries: WEnum::Value(primaries),
            } => told.output_primaries = Some(primaries),
            wp_image_description_info_v1::Event::TargetPrimaries {
                r_x,
                r_y,
                g_x,
                g_y,
                b_x,
                b_y,
                w_x,
                w_y,
            } => {
                told.output_target_primaries =
                    Some([(r_x, r_y), (g_x, g_y), (b_x, b_y), (w_x, w_y)]);
            }
            wp_image_description_info_v1::Event::TfNamed {
                tf: WEnum::Value(tf),
            } => told.output_transfer = Some(tf),
            wp_image_description_info_v1::Event::Luminances {
                min_lum,
                max_lum,
                reference_lum,
            } => told.output_luminances = Some((min_lum, max_lum, reference_lum)),
            wp_image_description_info_v1::Event::TargetLuminance { min_lum, max_lum } => {
                told.output_target_luminance = Some((min_lum, max_lum));
            }
            wp_image_description_info_v1::Event::Done => told.done = true,
            _ => {}
        }
    }
}

macro_rules! ignored {
    ($($interface:ty),*) => {$(
        impl Dispatch<$interface, ()> for Told {
            fn event(_: &mut Self, _: &$interface, _: <$interface as wayland_client::Proxy>::Event, (): &(), _: &Connection, _: &QueueHandle<Self>) {}
        }
    )*};
}

ignored!(
    WpColorManagementOutputV1,
    WpColorManagementSurfaceV1,
    WpImageDescriptionCreatorParamsV1,
    WlCompositor,
    WlOutput,
    WlSurface
);

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Told {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
