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
