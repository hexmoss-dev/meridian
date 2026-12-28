use std::{
    io::Write,
    os::{fd::AsFd, unix::net::UnixStream},
    thread,
    time::{Duration, Instant},
};

use calloop::EventLoop;
use wayland_client::{
    Connection, Dispatch, QueueHandle,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer::WlBuffer,
        wl_compositor::WlCompositor,
        wl_region::WlRegion,
        wl_registry::WlRegistry,
        wl_shm::{self, WlShm},
        wl_shm_pool::WlShmPool,
        wl_surface::WlSurface as ClientSurface,
    },
};
use wayland_protocols::ext::background_effect::v1::client::{
    ext_background_effect_manager_v1::ExtBackgroundEffectManagerV1,
    ext_background_effect_surface_v1::ExtBackgroundEffectSurfaceV1,
};

use super::super::*;
use crate::{
    Config,
    config::{BackendKind, SettingsSource},
    state::State,
};

#[test]
fn interactive_resize_glass_backdrop_reuses_bucketed_texture() {
    let mut renderer = renderer::open_test_software();
    let output = Rectangle::from_size((2880, 1800).into());
    let blur = thinned(4, 0.5, 1.75);
    let now = Instant::now();
    let mut panes = Panes::default();
    let key = Id::new();

    let mut allocs = 0usize;
    let mut last_id = None;
    for step in 0..=10 {
        let width = 400 + step * 10;
        let needed = Rectangle::new((100, 100).into(), (width, 200).into());
        panes
            .fit_in(
                &mut renderer,
                key,
                FitContext {
                    needed,
                    whole: needed,
                    move_bounds: output,
                    blur,
                    fourcc: DrmFourcc::Abgr8888,
                    allow_oversize: true,
                    intra_window: false,
                    stretched: false,
                    resizing: false,
                    last_within: None,
                    min_backdrop: None,
                    now,
                },
            )
            .expect("fit growing app glass");
        let id = panes.surfaces[&key].id;
        if last_id.replace(id) != Some(id) {
            allocs += 1;
        }
    }
    assert!(
        allocs <= 2,
        "stepping app glass width 400..=500 in 10 px steps must quantize to 128 px bucket, got {allocs} allocations"
    );
    assert!(
        panes.surfaces[&key].backdrop.area.size.w >= 512,
        "bucketed app backdrop width should quantize to 128 px step, got {:?}",
        panes.surfaces[&key].backdrop.area.size
    );
}

#[test]
fn growing_shell_card_backdrop_buckets_to_128_within_output() {
    let mut renderer = renderer::open_test_software();
    let output = Rectangle::from_size((2880, 1800).into());
    let blur = thinned(2, 0.25, 1.75);
    let now = Instant::now();
    let mut panes = Panes::default();
    let key = Id::new();

    let mut allocs = 0usize;
    let mut last_id = None;
    for height in [120, 140, 160, 180, 200, 220, 240, 250] {
        let needed = Rectangle::new((900, 160).into(), (1080, height).into());
        panes
            .fit_in(
                &mut renderer,
                key,
                FitContext {
                    needed,
                    whole: output,
                    move_bounds: output,
                    blur,
                    fourcc: DrmFourcc::Abgr8888,
                    allow_oversize: false,
                    intra_window: false,
                    stretched: false,
                    resizing: false,
                    last_within: None,
                    min_backdrop: None,
                    now,
                },
            )
            .expect("fit growing shell card");
        let id = panes.surfaces[&key].id;
        if last_id.replace(id) != Some(id) {
            allocs += 1;
        }
    }
    let area = panes.surfaces[&key].backdrop.area;
    assert_eq!(
        allocs, 2,
        "growing shell card height 120..=250 must allocate once initially and once on 128 px bucket, got {allocs}"
    );
    assert_eq!(
        area.size.h, 256,
        "bucketed shell card height should quantize to 128 px step, got {area:?}"
    );
    assert!(
        output.contains_rect(area),
        "growing shell card backdrop must remain contained within output: {area:?}"
    );
}

#[test]
fn active_resize_quantizes_to_128_and_holds_shrink_after_grace() {
    let mut renderer = renderer::open_test_software();
    let output = Rectangle::from_size((2880, 1800).into());
    let blur = thinned(4, 0.5, 1.75);
    let t0 = Instant::now();
    let mut panes = Panes::default();
    let key = Id::new();
    let make_ctx = |needed, resizing, now| FitContext {
        needed,
        whole: needed,
        move_bounds: output,
        blur,
        fourcc: DrmFourcc::Abgr8888,
        allow_oversize: true,
        intra_window: false,
        stretched: false,
        resizing,
        last_within: None,
        min_backdrop: None,
        now,
    };

    let mut allocs = 0usize;
    let mut last_id = None;
    for step in 0..=10 {
        let needed = Rectangle::new((100, 100).into(), (400 + step * 10, 200).into());
        panes
            .fit_in(&mut renderer, key, make_ctx(needed, true, t0))
            .expect("fit active resize app glass");
        let id = panes.surfaces[&key].id;
        if last_id.replace(id) != Some(id) {
            allocs += 1;
        }
    }
    assert_eq!(
        allocs, 1,
        "active resizing starts on a 128 px bucket so 400..=500 needs one allocation"
    );
    let big_id = panes.surfaces[&key].id;
    assert_eq!(panes.surfaces[&key].backdrop.area.size.w, 512);

    let shrunk = Rectangle::new((100, 100).into(), (120, 120).into());
    let while_resizing = t0 + Duration::from_secs(10);
    panes
        .fit_in(&mut renderer, key, make_ctx(shrunk, true, while_resizing))
        .expect("hold oversized backdrop while resizing");
    assert_eq!(
        panes.surfaces[&key].id, big_id,
        "active resize must keep oversized backdrop past SHRINK_AFTER"
    );

    panes
        .fit_in(
            &mut renderer,
            key,
            make_ctx(shrunk, false, while_resizing + Duration::from_secs(2)),
        )
        .expect("keep grace period immediately after resize ends");
    assert_eq!(
        panes.surfaces[&key].id, big_id,
        "post-resize grace window must run from when resizing ended"
    );

    panes
        .fit_in(
            &mut renderer,
            key,
            make_ctx(shrunk, false, while_resizing + Duration::from_secs(6)),
        )
        .expect("shrink after post-resize grace expires");
    assert_ne!(
        panes.surfaces[&key].id, big_id,
        "oversized backdrop must shrink once SHRINK_AFTER elapses after resize ends"
    );
    assert!(
        panes.spare.is_empty(),
        "expired oversized backdrop must drop immediately instead of staying in spare"
    );
}

#[test]
fn oversized_backdrop_within_large_window_shrinks_after_grace() {
    let mut renderer = renderer::open_test_software();
    let output = Rectangle::from_size((2880, 1800).into());
    let window = Rectangle::new((80, 80).into(), (800, 600).into());
    let blur = thinned(4, 0.5, 1.75);
    let t0 = Instant::now();
    let mut panes = Panes::default();
    let key = Id::new();

    let large = Rectangle::new((100, 100).into(), (512, 200).into());
    panes
        .fit_in(
            &mut renderer,
            key,
            FitContext {
                needed: large,
                whole: window,
                move_bounds: output,
                blur,
                fourcc: DrmFourcc::Abgr8888,
                allow_oversize: true,
                intra_window: true,
                stretched: false,
                resizing: false,
                last_within: Some(window),
                min_backdrop: None,
                now: t0,
            },
        )
        .expect("fit large backdrop inside window");
    let big_id = panes.surfaces[&key].id;

    let small = Rectangle::new((100, 100).into(), (120, 120).into());
    let small_ctx = |now| FitContext {
        needed: small,
        whole: window,
        move_bounds: output,
        blur,
        fourcc: DrmFourcc::Abgr8888,
        allow_oversize: true,
        intra_window: true,
        stretched: false,
        resizing: false,
        last_within: Some(window),
        min_backdrop: None,
        now,
    };

    panes
        .fit_in(&mut renderer, key, small_ctx(t0 + Duration::from_secs(1)))
        .expect("hold oversized backdrop inside grace");
    assert_eq!(panes.surfaces[&key].id, big_id);
    assert!(
        panes.spare_until().is_some(),
        "oversized backdrop inside larger window must schedule shrink deadline"
    );

    panes
        .fit_in(&mut renderer, key, small_ctx(t0 + Duration::from_secs(7)))
        .expect("shrink oversized backdrop inside larger window after grace");
    assert_ne!(
        panes.surfaces[&key].id, big_id,
        "oversized backdrop must shrink past 4x ratio even when contained in whole"
    );
    assert!(panes.spare.is_empty());

    // Idle expiry also drops an expired oversized surface directly without
    // leaving a stale deadline in spare_until().
    let mut idle_panes = Panes::default();
    idle_panes
        .fit_in(
            &mut renderer,
            key,
            FitContext {
                needed: large,
                whole: window,
                move_bounds: output,
                blur,
                fourcc: DrmFourcc::Abgr8888,
                allow_oversize: true,
                intra_window: true,
                stretched: false,
                resizing: false,
                last_within: Some(window),
                min_backdrop: None,
                now: t0 + Duration::from_secs(10),
            },
        )
        .expect("re-allocate large backdrop");
    idle_panes
        .fit_in(&mut renderer, key, small_ctx(t0 + Duration::from_secs(11)))
        .expect("mark oversized inside grace");
    let expire_at = idle_panes
        .spare_until()
        .expect("oversized surface exposes SHRINK_AFTER deadline");
    assert!(idle_panes.let_go_of_spare(expire_at + Duration::from_secs(1)));
    assert!(idle_panes.surfaces.is_empty());
    assert!(idle_panes.spare.is_empty());
    assert!(idle_panes.spare_until().is_none());
}

struct BlurClient;

impl Dispatch<WlRegistry, GlobalListContents> for BlurClient {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wayland_client::protocol::wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

macro_rules! noop_blur_dispatch {
    ($($ty:ty),+ $(,)?) => {
        $(
            impl Dispatch<$ty, ()> for BlurClient {
                fn event(
                    _: &mut Self,
                    _: &$ty,
                    _: <$ty as wayland_client::Proxy>::Event,
                    (): &(),
                    _: &Connection,
                    _: &QueueHandle<Self>,
                ) {
                }
            }
        )+
    };
}

noop_blur_dispatch!(
    WlCompositor,
    ClientSurface,
    WlShm,
    WlShmPool,
    WlBuffer,
    WlRegion,
    ExtBackgroundEffectManagerV1,
    ExtBackgroundEffectSurfaceV1,
);

fn glass_backdrop_texture(elements: &[OutputElement]) -> Option<Texture> {
    elements.iter().find_map(|el| match &el.draw {
        Draw::Effect {
            shader,
            input: crate::scene::Input::Texture(sampled),
            ..
        } if shader.name == crate::renderer::programs::glass::SHADER.name => {
            Some(sampled.image.clone())
        }
        _ => None,
    })
}

fn spawn_blurred_surface(
    state: &mut State,
    event_loop: &mut EventLoop<'static, State>,
) -> (WlSurface, thread::JoinHandle<()>) {
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    state.add_client(server_end);
    let client = thread::spawn(move || {
        let conn = Connection::from_socket(client_end).expect("connection");
        let (globals, mut queue) = registry_queue_init::<BlurClient>(&conn).expect("registry");
        let qh = queue.handle();
        let compositor: WlCompositor = globals.bind(&qh, 1..=6, ()).expect("wl_compositor");
        let shm: WlShm = globals.bind(&qh, 1..=1, ()).expect("wl_shm");
        let effects: ExtBackgroundEffectManagerV1 = globals
            .bind(&qh, 1..=1, ())
            .expect("ext_background_effect_manager_v1");
        let surface = compositor.create_surface(&qh, ());
        let mut file = tempfile::NamedTempFile::new().expect("shm");
        file.write_all(&vec![0xff; 200 * 140 * 4]).expect("fill");
        let pool = shm.create_pool(file.as_file().as_fd(), 200 * 140 * 4, &qh, ());
        let buffer = pool.create_buffer(0, 200, 140, 200 * 4, wl_shm::Format::Argb8888, &qh, ());
        let region = compositor.create_region(&qh, ());
        region.add(0, 0, 200, 140);
        let effect = effects.get_background_effect(&surface, &qh, ());
        effect.set_blur_region(Some(&region));
        surface.attach(Some(&buffer), 0, 0);
        surface.commit();
        let _ = conn.flush();
        while queue.blocking_dispatch(&mut BlurClient).is_ok() {}
        drop((
            effect, region, buffer, pool, file, surface, effects, shm, compositor,
        ));
    });

    let deadline = Instant::now() + Duration::from_secs(5);
    while state
        .shell
        .glazed
        .first()
        .is_none_or(|surface| crate::glass::glass_of(surface).is_none())
    {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for blur surface"
        );
        state
            .turn(event_loop, Some(Duration::from_millis(5)))
            .expect("turn");
    }
    (state.shell.glazed[0].clone(), client)
}

#[test]
fn frost_alone_reuses_persistent_scratch_panes_and_clears_when_glass_disables() {
    let mut event_loop = EventLoop::try_new().expect("event loop");
    let mut config = Config {
        backend: BackendKind::Headless { outputs: 1 },
        output_size: Some(Size::from((400, 300))),
        settings: SettingsSource::Fixed,
        ..Config::default()
    };
    config.desktop.animations.enabled = false;
    let mut state = State::new(&config, &mut event_loop, false).expect("headless state");
    let (surface, client) = spawn_blurred_surface(&mut state, &mut event_loop);
    let surface_id = crate::scene::surface_id(&surface);
    let size = Size::from((300, 200));
    let make_elements = || {
        vec![
            OutputElement::new(
                surface_id,
                Rectangle::new((20, 20).into(), (200, 140).into()),
                Draw::Solid([0.0; 4]),
            ),
            OutputElement::new(
                Id::new(),
                Rectangle::new((0, 0).into(), (150, 200).into()),
                Draw::Solid([0.9, 0.1, 0.1, 1.0]),
            ),
            OutputElement::new(
                Id::new(),
                Rectangle::new((150, 0).into(), (150, 200).into()),
                Draw::Solid([0.1, 0.2, 0.9, 1.0]),
            ),
        ]
    };

    let renderer = &mut state.backend.gpu_mut().renderer;
    let mut first = make_elements();
    frost_alone(
        renderer,
        &Target::SDR,
        size,
        1.0,
        (std::slice::from_ref(&surface), &[]),
        Optics::default(),
        &mut first,
    );
    let tex1 = glass_backdrop_texture(&first).expect("first glass backdrop");

    let mut second = make_elements();
    frost_alone(
        renderer,
        &Target::SDR,
        size,
        1.0,
        (std::slice::from_ref(&surface), &[]),
        Optics::default(),
        &mut second,
    );
    let tex2 = glass_backdrop_texture(&second).expect("second glass backdrop");
    assert!(
        tex1.same(&tex2),
        "frost_alone must reuse persistent scratch Panes backdrop instead of reallocating"
    );

    Panes::default().clear_backdrops();
    let mut third = make_elements();
    frost_alone(
        renderer,
        &Target::SDR,
        size,
        1.0,
        (std::slice::from_ref(&surface), &[]),
        Optics::default(),
        &mut third,
    );
    let tex3 = glass_backdrop_texture(&third).expect("third glass backdrop");
    assert!(
        !tex2.same(&tex3),
        "clear_backdrops when glass turns off must drop persistent scratch Panes"
    );
    Panes::default().clear_backdrops();

    drop((state, event_loop));
    client.join().expect("blur client");
}
