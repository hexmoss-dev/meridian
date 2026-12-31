use std::{
    os::unix::net::UnixStream,
    sync::{Arc, atomic::AtomicBool},
};

use meridian_canvas::{Edit, limits};
use wayland_server::{
    Client, DataInit, Dispatch, Display, DisplayHandle,
    backend::{ClientData, ClientId, DisconnectReason},
};

use super::{
    protocol::{FontObject, ImageObject},
    *,
};
use crate::compositor::test_surfaces::SurfaceTree;

struct DummyClient;

impl ClientData for DummyClient {
    fn initialized(&self, _: ClientId) {}
    fn disconnected(&self, _: ClientId, _: DisconnectReason) {}
}

pub(crate) struct CanvasHarness {
    _display: Display<Self>,
    _peer: UnixStream,
    handle: DisplayHandle,
    client: Client,
}

impl Dispatch<MeridianCanvasV1, ()> for CanvasHarness {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &MeridianCanvasV1,
        _: meridian_canvas_v1::Request,
        (): &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}

impl CanvasHarness {
    pub(crate) fn new() -> Self {
        let display = Display::<Self>::new().expect("wayland display");
        let (server, peer) = UnixStream::pair().expect("socket pair");
        let mut handle = display.handle();
        let client = handle
            .insert_client(server, Arc::new(DummyClient))
            .expect("test client");
        Self {
            _display: display,
            _peer: peer,
            handle,
            client,
        }
    }

    pub(crate) fn canvas(&self) -> MeridianCanvasV1 {
        self.client
            .create_resource::<MeridianCanvasV1, (), Self>(&self.handle, 1, ())
            .expect("canvas resource")
    }

    pub(crate) fn shared() -> Arc<Shared> {
        Arc::new(Shared::new())
    }
}

fn encode_size(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    Edit::Size { width, height }.write(&mut bytes);
    bytes
}

#[test]
fn merge_into_invalidates_scanned_size_across_restart() {
    let surfaces = SurfaceTree::new();
    let surface = surfaces.surface();
    let harness = CanvasHarness::new();

    let mut commit_1 = Edits(
        vec![Step::Bytes(encode_size(500, 500))],
        ScannedSize::Changed((500, 500)),
    );
    let commit_2 = Edits(
        vec![
            Step::End,
            Step::Start {
                object: harness.canvas(),
                resources: Arc::new(Shared::new()),
            },
        ],
        ScannedSize::Unchanged,
    );
    commit_2.merge_into(&mut commit_1);

    with_states(&surface, |states| {
        *states.cached_state.get::<Edits>().current() = commit_1;
        assert_eq!(incoming_size(states), IncomingSize::Hidden);
    });
}

#[test]
fn merge_into_recalculates_size_after_restart_with_following_size() {
    let surfaces = SurfaceTree::new();
    let surface = surfaces.surface();
    let harness = CanvasHarness::new();

    let mut commit_1 = Edits(
        vec![Step::Bytes(encode_size(500, 500))],
        ScannedSize::Changed((500, 500)),
    );
    let commit_2 = Edits(
        vec![
            Step::End,
            Step::Start {
                object: harness.canvas(),
                resources: Arc::new(Shared::new()),
            },
            Step::Bytes(encode_size(240, 120)),
        ],
        ScannedSize::Unscanned,
    );
    commit_2.merge_into(&mut commit_1);

    with_states(&surface, |states| {
        *states.cached_state.get::<Edits>().current() = commit_1;
        assert_eq!(
            incoming_size(states),
            IncomingSize::Shown(Size::from((240, 120)))
        );
    });
}

#[test]
fn merge_into_caps_coalesced_edit_bytes() {
    let half_plus = limits::EDIT_BYTES / 2 + 1024;
    let mut merged = Edits(
        vec![Step::Bytes(vec![0u8; half_plus])],
        ScannedSize::Unscanned,
    );
    let overflow = Edits(
        vec![Step::Bytes(vec![0u8; half_plus])],
        ScannedSize::Unscanned,
    );
    overflow.merge_into(&mut merged);

    assert!(
        merged.bytes() <= limits::EDIT_BYTES,
        "coalesced edits grew to {} bytes past {}",
        merged.bytes(),
        limits::EDIT_BYTES
    );
    assert!(merged.0.iter().any(|step| matches!(step, Step::TooLarge)));

    let extra = Edits(vec![Step::Bytes(vec![0u8; 4096])], ScannedSize::Unscanned);
    extra.merge_into(&mut merged);
    assert!(merged.bytes() <= limits::EDIT_BYTES);
}

#[test]
fn merge_into_preserves_unscanned_bytes_when_later_commit_is_unchanged() {
    let surfaces = SurfaceTree::new();
    let surface = surfaces.surface();
    let harness = CanvasHarness::new();

    let mut commit_1 = Edits(
        vec![
            Step::Start {
                object: harness.canvas(),
                resources: Arc::new(Shared::new()),
            },
            Step::Bytes(encode_size(320, 180)),
        ],
        ScannedSize::Unscanned,
    );
    let commit_2 = Edits(vec![Step::Round(8)], ScannedSize::Unchanged);
    commit_2.merge_into(&mut commit_1);

    with_states(&surface, |states| {
        *states.cached_state.get::<Edits>().current() = commit_1;
        assert_eq!(
            incoming_size(states),
            IncomingSize::Shown(Size::from((320, 180)))
        );
    });
}

#[test]
fn unowned_font_and_image_objects_preserve_live_handles() {
    let resources = Arc::new(Shared::new());
    resources.get().borrow_mut().read_font(7);
    resources.get().borrow_mut().create_image_slot(9);

    let rejected_font = FontObject {
        handle: 7,
        resources: Arc::clone(&resources),
        owned: false,
    };
    rejected_font.release();
    assert!(resources.get().borrow().has_font(7));

    let rejected_image = ImageObject {
        handle: 9,
        resources: Arc::clone(&resources),
        owned: AtomicBool::new(false),
    };
    rejected_image.release();
    assert!(resources.get().borrow().image_handle_used(9));

    let live_font = FontObject {
        handle: 7,
        resources: Arc::clone(&resources),
        owned: true,
    };
    live_font.release();
    assert!(!resources.get().borrow().has_font(7));

    let live_image = ImageObject {
        handle: 9,
        resources: Arc::clone(&resources),
        owned: AtomicBool::new(true),
    };
    live_image.release();
    assert!(!resources.get().borrow().image_handle_used(9));
}

fn register_encoded_dmabuf_source(
    harness: &CanvasHarness,
    renderer: &mut Renderer,
    resources: &Arc<Shared>,
    format: meridian_kms::Format,
    encoding: meridian_vulkan::Encoding,
) -> crate::dmabuf::Dmabuf {
    use wayland_server::protocol::wl_buffer::WlBuffer;

    let buffer = harness
        .client
        .create_resource::<WlBuffer, (), CanvasHarness>(&harness.handle, 1, ())
        .expect("wl_buffer");
    let fd = rustix::fs::memfd_create(c"canvas-dmabuf-test", rustix::fs::MemfdFlags::CLOEXEC)
        .expect("memfd");
    let dmabuf = crate::dmabuf::Dmabuf::new(
        Size::<i32, Buffer>::from((64, 64)),
        format,
        false,
        vec![crate::dmabuf::DmabufPlane {
            fd,
            offset: 0,
            stride: 64,
        }],
    )
    .expect("dmabuf");
    let tex = renderer
        .import_memory(
            vec![0xFF_u8; 64 * 64 * 4].as_slice(),
            u32::from_le_bytes(*b"XR24"),
            (64, 64),
            64 * 4,
            false,
        )
        .expect("texture");
    let mut table = resources.get().borrow_mut();
    table.set_image(
        1,
        crate::render::canvas::model::Image {
            texture: tex,
            held: Some(scene::Held::new(scene::ClientBuffer::of(
                buffer,
                dmabuf.clone(),
                encoding,
            ))),
            content: None,
        },
    );
    table.create_image_slot(10);
    dmabuf
}

#[test]
fn present_slot_preserves_client_buffer_encoding_for_direct_scanout() {
    use meridian_canvas::{Image as CanvasImage, ImageId, NodeData, NodeId, Rect, Transform};
    use meridian_kms::Format;

    let surfaces = SurfaceTree::new();
    let surface = surfaces.surface();
    let harness = CanvasHarness::new();
    let mut renderer = crate::renderer::open_test_software();
    let resources = Arc::new(Shared::new());
    let format = Format {
        fourcc: u32::from_le_bytes(*b"NV12"),
        modifier: 0,
    };
    let encoding = meridian_vulkan::Encoding {
        matrix: meridian_vulkan::Matrix::Bt601,
        full_range: true,
    };
    let dmabuf =
        register_encoded_dmabuf_source(&harness, &mut renderer, &resources, format, encoding);

    let mut edit_bytes = encode_size(64, 64);
    let node_id = NodeId(std::num::NonZeroU32::MIN);
    Edit::Node {
        id: node_id,
        node: NodeData::Image(CanvasImage {
            rect: Rect {
                x: 0.0,
                y: 0.0,
                width: 64.0,
                height: 64.0,
            },
            image: ImageId(10),
            source: None,
            radii: [0.0; 4],
            blocks: 0,
            transform: Transform::Normal,
            tint: None,
        }),
    }
    .write(&mut edit_bytes);
    Edit::Root(Some(node_id)).write(&mut edit_bytes);

    let now = Instant::now();
    with_states(&surface, |states| {
        *states.cached_state.get::<Edits>().current() = Edits(
            vec![
                Step::Start {
                    object: harness.canvas(),
                    resources: Arc::clone(&resources),
                },
                Step::Bytes(edit_bytes),
                Step::Present {
                    slot: 10,
                    source: 1,
                    acquire: None,
                    release: None,
                },
            ],
            ScannedSize::Unscanned,
        );
        let content = committed(states, now, Animations::default(), &mut renderer);
        assert_eq!(content, Content::Shown(Size::from((64, 64))));

        let gpu_glyphs = crate::render::text::Glyphs::default();
        let gpu_icons = crate::render::icon::Icons::default();
        let raster = RefCell::default();
        let painting = Painting {
            now,
            target: &crate::render::target::Target::SDR,
            area: None,
            glyphs: &gpu_glyphs,
            icons: &gpu_icons,
            raster: &raster,
            shape: None,
            stretch: crate::geometry::Scale::from(1.0),
            stretch_resolution: 1.0,
            display: true,
            defer_glass_corners: false,
        };
        let spot = Spot {
            origin: crate::geometry::Point::default(),
            scale: crate::geometry::Scale::from(1.0),
            alpha: 1.0,
        };
        let elements = with_canvas(states, |canvas| {
            canvas.elements(&mut renderer, spot, painting)
        })
        .expect("canvas elements");
        assert_eq!(elements.len(), 1);
        let cb = scene::client_buffer(&elements[0])
            .expect("present_slot must preserve ClientBuffer on the slot's element");
        assert_eq!(cb.dmabuf.format(), format);
        assert_eq!(cb.encoding, encoding);
        assert_eq!(cb.dmabuf.weak(), dmabuf.weak());
        assert_eq!(elements[0].opaque, vec![elements[0].geometry]);
    });
}

impl Dispatch<wayland_server::protocol::wl_buffer::WlBuffer, ()> for CanvasHarness {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &wayland_server::protocol::wl_buffer::WlBuffer,
        _: wayland_server::protocol::wl_buffer::Request,
        (): &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}
