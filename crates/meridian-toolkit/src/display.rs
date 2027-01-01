//! The connection to Meridian, read on the thread's loop as its events
//! come.

mod events;
mod protocol;

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    fmt,
    os::unix::net::UnixStream,
    rc::{Rc, Weak},
    sync::Arc,
};

use meridian_canvas::{FontId, ImageId};
use meridian_text::{FontData, Typesetter};
use wayland_client::{
    Connection, EventQueue, Proxy, QueueHandle,
    backend::ObjectId,
    globals::registry_queue_init,
    protocol::{
        wl_compositor::WlCompositor, wl_output::WlOutput, wl_seat::WlSeat, wl_shm::WlShm,
        wl_surface::WlSurface,
    },
};
use wayland_protocols::{
    ext::session_lock::v1::client::ext_session_lock_manager_v1::ExtSessionLockManagerV1,
    wp::cursor_shape::v1::client::wp_cursor_shape_manager_v1::WpCursorShapeManagerV1,
    wp::input_timestamps::zv1::client::zwp_input_timestamps_manager_v1::ZwpInputTimestampsManagerV1,
    wp::keyboard_shortcuts_inhibit::zv1::client::zwp_keyboard_shortcuts_inhibit_manager_v1::ZwpKeyboardShortcutsInhibitManagerV1,
    wp::linux_dmabuf::zv1::client::{
        zwp_linux_dmabuf_feedback_v1::ZwpLinuxDmabufFeedbackV1,
        zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
    },
    wp::pointer_constraints::zv1::client::zwp_pointer_constraints_v1::ZwpPointerConstraintsV1,
    wp::pointer_gestures::zv1::client::zwp_pointer_gestures_v1::ZwpPointerGesturesV1,
    wp::relative_pointer::zv1::client::zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1,
    wp::text_input::zv3::client::zwp_text_input_manager_v3::ZwpTextInputManagerV3,
    xdg::{
        activation::v1::client::xdg_activation_v1::XdgActivationV1,
        dialog::v1::client::xdg_wm_dialog_v1::XdgWmDialogV1,
        foreign::zv2::client::{
            zxdg_exporter_v2::ZxdgExporterV2, zxdg_importer_v2::ZxdgImporterV2,
        },
        shell::client::xdg_wm_base::XdgWmBase,
        system_bell::v1::client::xdg_system_bell_v1::XdgSystemBellV1,
        toplevel_drag::v1::client::xdg_toplevel_drag_manager_v1::XdgToplevelDragManagerV1,
        toplevel_tag::v1::client::xdg_toplevel_tag_manager_v1::XdgToplevelTagManagerV1,
    },
};
use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_shell_v1::ZwlrLayerShellV1;

#[cfg(test)]
use self::events::{dispatch_lost, flush_or_arm};
pub(crate) use self::protocol::dispatch_until;
#[cfg(feature = "own-drawing")]
use self::protocol::own_drawing;
#[cfg(test)]
use self::protocol::{CANVAS_MAX_VERSION, CANVAS_MIN_VERSION, negotiated_canvas_version};
use self::protocol::{bind_canvas_manager, bind_heard};
#[cfg(feature = "own-drawing")]
use crate::drawing::{self, OwnDrawing};
use crate::{
    carry::Taking,
    clipboard::Clipboard,
    draw,
    error::ArcError,
    lock,
    outputs::{Output, Outputs},
    picture::Pictures,
    protocol::{
        app_menu::meridian_app_menu_manager_v1::MeridianAppMenuManagerV1,
        haptics::meridian_haptics_v1::MeridianHapticsV1,
        meridian_canvas_font_v1::MeridianCanvasFontV1,
        meridian_canvas_manager_v1::MeridianCanvasManagerV1, meridian_canvas_v1::MeridianCanvasV1,
    },
    seat,
};

/// Hardware-preferred dmabuf formats and target device for a tranche.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct DmabufTranche {
    pub target_device: u64,
    pub formats: Vec<(u32, u64)>,
    pub scanout: bool,
}

/// Default dmabuf feedback advertised by the compositor.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct DmabufFeedback {
    pub main_device: u64,
    pub tranches: Vec<DmabufTranche>,
}

/// Shared Vulkan device used by the toolkit when drawing canvases itself.
#[cfg(feature = "own-drawing")]
#[derive(Clone)]
pub struct SharedVulkan {
    device: Arc<meridian_vulkan::Device>,
}

#[cfg(feature = "own-drawing")]
impl fmt::Debug for SharedVulkan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SharedVulkan").finish_non_exhaustive()
    }
}

#[cfg(feature = "own-drawing")]
impl SharedVulkan {
    /// Returns the shared Vulkan logical device used for in-process drawing.
    pub fn device(&self) -> &Arc<meridian_vulkan::Device> {
        &self.device
    }
}

/// Why there is no connection to Meridian.
#[derive(Debug, Clone, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error("cannot reach the compositor: {0}")]
    Connect(#[source] ArcError),
    #[error("cannot list the compositor's globals: {0}")]
    Globals(#[source] ArcError),
    #[error("the compositor has no {0}")]
    Missing(&'static str),
    #[error("the compositor did not answer: {0}")]
    Unanswered(#[source] ArcError),
    #[error("cannot draw: {0}")]
    Drawing(#[source] ArcError),
}

/// A connection to Meridian. Its events are read on the thread's loop,
/// which has to run for anything to show.
#[derive(Clone)]
pub struct Display(pub(crate) Rc<Shared>);

impl fmt::Debug for Display {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Display")
            .field("lost", &self.0.lost.get())
            .field("draws_itself", &self.draws_itself())
            .finish()
    }
}

pub(crate) struct Shared {
    pub(crate) connection: Connection,
    queue: RefCell<EventQueue<Heard>>,
    pub(crate) heard: RefCell<Heard>,
    pub(crate) handle: QueueHandle<Heard>,
    pub(crate) globals: Globals,
    pub(crate) fonts: RefCell<Fonts>,
    pub(crate) pictures: RefCell<Pictures>,
    pub(crate) locks: RefCell<Vec<Weak<lock::Held>>>,
    changed: RefCell<Vec<Box<dyn Fn()>>>,
    outputs_changed: RefCell<Vec<OutputsChanged>>,
    caps_lock_changed: RefCell<Vec<CapsLockChanged>>,
    touchscreen_changed: RefCell<Vec<TouchscreenChanged>>,
    pub(crate) motor_changed: RefCell<Vec<MotorChanged>>,
    clipboard_files_lost: RefCell<Vec<Box<dyn Fn()>>>,
    lost: Cell<bool>,
    lost_told: RefCell<Vec<Box<dyn Fn()>>>,
    repeat: RefCell<Option<meridian_loop::Source>>,
    #[cfg(feature = "own-drawing")]
    resting: RefCell<Option<meridian_loop::Source>>,
    reading: RefCell<Option<meridian_loop::Source>>,
    writing: Rc<RefCell<Option<meridian_loop::Source>>>,
    canvases: RefCell<HashMap<ObjectId, (WlSurface, MeridianCanvasV1)>>,
    dmabuf_feedback: RefCell<Option<DmabufFeedback>>,
    dmabuf_formats: RefCell<Arc<HashSet<(u32, u64)>>>,
}

pub(crate) struct Globals {
    pub(crate) compositor: WlCompositor,
    pub(crate) shm: Option<WlShm>,
    pub(crate) layer_shell: Option<ZwlrLayerShellV1>,
    pub(crate) wm_base: XdgWmBase,
    pub(crate) canvases: Canvases,
}

#[derive(Clone)]
pub(crate) enum Canvases {
    Compositor(MeridianCanvasManagerV1),
    #[cfg(feature = "own-drawing")]
    Own(Rc<OwnDrawing>),
}

pub(crate) struct Fonts {
    canvases: Canvases,
    handle: QueueHandle<Heard>,
    made: HashMap<(u64, u32), Vec<Variation>>,
    count: u32,
}

type Variation = (Vec<i16>, MadeFont);

type MadeFont = (FontId, Option<MeridianCanvasFontV1>);

impl draw::Fonts for Fonts {
    fn font(
        &mut self,
        typesetter: &mut Typesetter,
        font: &FontData,
        coords: &[i16],
    ) -> Option<FontId> {
        let faces = self.made.entry((font.data.id(), font.index)).or_default();
        if let Some((_, (id, _))) = faces.iter().find(|(made, _)| made == coords) {
            return Some(*id);
        }
        let id = FontId(self.count);
        let object = match &self.canvases {
            Canvases::Compositor(manager) => {
                let (path, index) = typesetter.source(font)?;
                let Some(name) = path.to_str() else {
                    tracing::warn!("cannot name {} to the compositor", path.display());
                    return None;
                };
                Some(
                    manager.create_font(
                        id.0,
                        name.to_owned(),
                        index,
                        coords
                            .iter()
                            .flat_map(|coord| coord.to_ne_bytes())
                            .collect(),
                        &self.handle,
                        path,
                    ),
                )
            }
            #[cfg(feature = "own-drawing")]
            Canvases::Own(drawing) => {
                if !drawing.font(id, font, coords) {
                    return None;
                }
                None
            }
        };
        self.count += 1;
        faces.push((coords.to_owned(), (id, object)));
        Some(id)
    }
}

type OutputsChanged = Box<dyn Fn(&[Output])>;
type CapsLockChanged = Box<dyn Fn(bool)>;
type TouchscreenChanged = Box<dyn Fn(bool)>;
type MotorChanged = Box<dyn Fn(bool)>;

#[derive(Default)]
pub(crate) struct Heard {
    pub(crate) changed: bool,
    pub(crate) outputs_changed: bool,
    pub(crate) caps_lock_changed: bool,
    pub(crate) touchscreen_changed: bool,
    pub(crate) motor_changed: bool,
    pub(crate) clipboard_files_lost: bool,
    pub(crate) pointers: HashSet<ObjectId>,
    pub(crate) touchscreens: HashSet<ObjectId>,
    pub(crate) outputs: Outputs,
    pub(crate) pressed: Option<(WlSeat, u32)>,
    pub(crate) pointer_pressed: Option<(WlSeat, u32)>,
    pub(crate) touch_serials: HashMap<i32, (WlSeat, u32)>,
    pub(crate) grab_serial: Option<(WlSeat, u32)>,
    pub(crate) menus: Vec<WlSurface>,
    pub(crate) seats: Vec<WlSeat>,
    pub(crate) keys: seat::Keys,
    text_inputs: Option<ZwpTextInputManagerV3>,
    pub(crate) clipboard: Clipboard,
    pub(crate) taking: Taking,
    pub(crate) session_lock: Option<ExtSessionLockManagerV1>,
    pub(crate) cursor_shapes: Option<WpCursorShapeManagerV1>,
    pub(crate) input_timestamps: Option<ZwpInputTimestampsManagerV1>,
    pub(crate) pointer_constraints: Option<ZwpPointerConstraintsV1>,
    pub(crate) pointer_gestures: Option<ZwpPointerGesturesV1>,
    pub(crate) relative_pointer: Option<ZwpRelativePointerManagerV1>,
    pub(crate) activation: Option<XdgActivationV1>,
    pub(crate) system_bell: Option<XdgSystemBellV1>,
    pub(crate) importer: Option<ZxdgImporterV2>,
    pub(crate) dialogs: Option<XdgWmDialogV1>,
    pub(crate) toplevel_drags: Option<XdgToplevelDragManagerV1>,
    pub(crate) toplevel_tags: Option<XdgToplevelTagManagerV1>,
    pub(crate) exporter: Option<ZxdgExporterV2>,
    pub(crate) shortcuts_inhibit: Option<ZwpKeyboardShortcutsInhibitManagerV1>,
    pub(crate) haptics: Option<MeridianHapticsV1>,
    pub(crate) app_menus: Option<MeridianAppMenuManagerV1>,
    pub(crate) motor: bool,
    pub(crate) pictured: Vec<(ImageId, Option<(u32, u32)>)>,
    main_device: Option<u64>,
    format_table: Vec<(u32, u64)>,
    offered: Vec<(u32, u64)>,
    pub(crate) offered_set: HashSet<(u32, u64)>,
    tranches: Vec<DmabufTranche>,
    tranche_target: Option<u64>,
    tranche_formats: Vec<(u32, u64)>,
    tranche_scanout: bool,
}

impl Display {
    /// Connects to the compositor `WAYLAND_DISPLAY` names.
    ///
    /// # Errors
    /// When there is none, or it lacks a global the toolkit needs.
    pub fn connect() -> Result<Self, Error> {
        Self::on(
            Connection::connect_to_env().map_err(|error| Error::Connect(ArcError::new(error)))?,
        )
    }

    /// Talks to the compositor over `stream`.
    ///
    /// # Errors
    /// When it lacks a global the toolkit needs.
    pub fn from_socket(stream: UnixStream) -> Result<Self, Error> {
        Self::on(
            Connection::from_socket(stream)
                .map_err(|error| Error::Connect(ArcError::new(error)))?,
        )
    }

    fn on(connection: Connection) -> Result<Self, Error> {
        #[cfg_attr(
            not(feature = "own-drawing"),
            expect(unused_mut, reason = "mut needed only by own_drawing")
        )]
        let (globals, mut queue) = registry_queue_init::<Heard>(&connection)
            .map_err(|error| Error::Globals(ArcError::new(error)))?;
        let handle = queue.handle();
        let compositor = globals
            .bind(&handle, 4..=6, ())
            .map_err(|_| Error::Missing("wl_compositor (v4..=6)"))?;
        let layer_shell = globals.bind(&handle, 1..=4, ()).ok();
        let wm_base = globals
            .bind(&handle, 3..=7, ())
            .map_err(|_| Error::Missing("xdg_wm_base (v3..=7)"))?;
        let manager = bind_canvas_manager(&globals, &handle);
        let shm: Option<WlShm> = globals.bind(&handle, 1..=1, ()).ok();
        let dmabuf: Option<ZwpLinuxDmabufV1> = globals.bind(&handle, 3..=5, ()).ok();
        #[cfg_attr(
            not(feature = "own-drawing"),
            expect(unused_mut, reason = "mut needed only by own_drawing")
        )]
        let mut heard = bind_heard(&globals, &handle);
        let compositor_feedback = manager.as_ref().and_then(|_| {
            dmabuf
                .as_ref()
                .filter(|dmabuf| dmabuf.version() >= 4)
                .map(|dmabuf| dmabuf.get_default_feedback(&handle, ()))
        });
        let canvases = if let Some(manager) = manager {
            Canvases::Compositor(manager)
        } else {
            #[cfg(feature = "own-drawing")]
            {
                Canvases::Own(Rc::new(own_drawing(
                    &globals,
                    &compositor,
                    &mut queue,
                    &mut heard,
                    dmabuf.as_ref(),
                    shm.as_ref(),
                )?))
            }
            #[cfg(not(feature = "own-drawing"))]
            {
                return Err(Error::Missing(
                    "meridian_canvas_manager_v1 (v15; enable the own-drawing feature to draw on older or other compositors)",
                ));
            }
        };
        let bound = Globals {
            compositor,
            shm: shm.clone(),
            layer_shell,
            wm_base,
            canvases,
        };
        let fonts = Fonts {
            canvases: bound.canvases.clone(),
            handle: handle.clone(),
            made: HashMap::new(),
            count: 0,
        };
        let display = Self(Rc::new_cyclic(|shared| Shared {
            pictures: RefCell::new(Pictures::new(
                bound.canvases.clone(),
                (shm, dmabuf),
                handle.clone(),
                shared.clone(),
            )),
            connection,
            queue: RefCell::new(queue),
            heard: RefCell::new(heard),
            handle,
            globals: bound,
            fonts: RefCell::new(fonts),
            locks: RefCell::default(),
            changed: RefCell::default(),
            outputs_changed: RefCell::default(),
            caps_lock_changed: RefCell::default(),
            touchscreen_changed: RefCell::default(),
            clipboard_files_lost: RefCell::default(),
            motor_changed: RefCell::default(),
            lost: Cell::new(false),
            lost_told: RefCell::default(),
            repeat: RefCell::default(),
            #[cfg(feature = "own-drawing")]
            resting: RefCell::default(),
            reading: RefCell::default(),
            writing: Rc::default(),
            canvases: RefCell::default(),
            dmabuf_feedback: RefCell::default(),
            dmabuf_formats: RefCell::default(),
        }));
        display.finish_init(compositor_feedback);
        Ok(display)
    }

    fn finish_init(&self, compositor_feedback: Option<ZwpLinuxDmabufFeedbackV1>) {
        #[cfg(feature = "own-drawing")]
        if let Canvases::Own(drawing) = &self.0.globals.canvases {
            drawing.enable_idle_cleanup();
            let weak = Rc::downgrade(&self.0);
            drawing.wake_on_icons(move || {
                if let Some(shared) = weak.upgrade() {
                    let changed = match &shared.globals.canvases {
                        Canvases::Own(drawing) => drawing.take_up_icons(),
                        Canvases::Compositor(_) => false,
                    };
                    if changed {
                        Self(shared).tell();
                    }
                }
            });
        }
        // The outputs' names and sizes, before anything is put on them.
        self.roundtrip();
        if let Some(feedback) = compositor_feedback {
            feedback.destroy();
        }
        {
            let heard = self.0.heard.borrow();
            if let Some(main_device) = heard.main_device {
                self.0.dmabuf_feedback.replace(Some(DmabufFeedback {
                    main_device,
                    tranches: heard.tranches.clone(),
                }));
            }
            let formats = match &self.0.globals.canvases {
                Canvases::Compositor(_) => Arc::new(heard.offered_set.clone()),
                #[cfg(feature = "own-drawing")]
                Canvases::Own(drawing) => drawing.sampled_dmabuf_formats(),
            };
            self.0.dmabuf_formats.replace(formats);
        }
        self.read_as_events_come();
    }

    pub(crate) fn shared(&self) -> &Shared {
        &self.0
    }

    #[cfg_attr(
        not(feature = "own-drawing"),
        expect(
            clippy::unused_self,
            reason = "inspects self when own-drawing is enabled"
        )
    )]
    pub(crate) fn draws_itself(&self) -> bool {
        #[cfg(feature = "own-drawing")]
        {
            matches!(self.0.globals.canvases, Canvases::Own(_))
        }
        #[cfg(not(feature = "own-drawing"))]
        {
            false
        }
    }

    /// Default dmabuf feedback advertised by the compositor, when available.
    pub fn dmabuf_feedback(&self) -> Option<DmabufFeedback> {
        self.0.dmabuf_feedback.borrow().clone()
    }

    pub(crate) fn supports_dmabuf_format(&self, fourcc: u32, modifier: u64) -> bool {
        match &self.0.globals.canvases {
            Canvases::Compositor(_) => self
                .0
                .heard
                .borrow()
                .offered_set
                .contains(&(fourcc, modifier)),
            #[cfg(feature = "own-drawing")]
            Canvases::Own(drawing) => drawing.supports_sampled_dmabuf(fourcc, modifier),
        }
    }

    pub(crate) fn dmabuf_formats_snapshot(&self) -> Arc<HashSet<(u32, u64)>> {
        match &self.0.globals.canvases {
            Canvases::Compositor(_) => {
                let heard = self.0.heard.borrow();
                let mut cached = self.0.dmabuf_formats.borrow_mut();
                if cached.len() != heard.offered_set.len() {
                    *cached = Arc::new(heard.offered_set.clone());
                }
                Arc::clone(&cached)
            }
            #[cfg(feature = "own-drawing")]
            Canvases::Own(drawing) => drawing.sampled_dmabuf_formats(),
        }
    }

    #[cfg(any(test, feature = "video"))]
    pub(crate) fn dmabuf_main_device(&self) -> Option<u64> {
        match &self.0.globals.canvases {
            Canvases::Compositor(_) => self
                .0
                .dmabuf_feedback
                .borrow()
                .as_ref()
                .map(|fb| fb.main_device),
            #[cfg(feature = "own-drawing")]
            Canvases::Own(drawing) => drawing.render_node(),
        }
    }

    /// Shared Vulkan device when the toolkit draws canvases itself; `None`
    /// when the compositor draws them.
    #[cfg(feature = "own-drawing")]
    pub fn shared_vulkan(&self) -> Option<SharedVulkan> {
        match &self.0.globals.canvases {
            Canvases::Own(drawing) => Some(SharedVulkan {
                device: drawing.device(),
            }),
            Canvases::Compositor(_) => None,
        }
    }

    pub(crate) fn register_canvas(&self, surface: &WlSurface, canvas: &MeridianCanvasV1) {
        self.0
            .canvases
            .borrow_mut()
            .insert(surface.id(), (surface.clone(), canvas.clone()));
    }

    pub(crate) fn unregister_canvas(&self, surface: &WlSurface) {
        self.0.canvases.borrow_mut().remove(&surface.id());
    }

    pub(crate) fn canvas_for(&self, id: &ObjectId) -> Option<(WlSurface, MeridianCanvasV1)> {
        self.0.canvases.borrow().get(id).cloned()
    }

    pub(crate) fn single_canvas(&self) -> Option<(WlSurface, MeridianCanvasV1)> {
        let canvases = self.0.canvases.borrow();
        (canvases.len() == 1)
            .then(|| canvases.values().next().cloned())
            .flatten()
    }

    #[cfg_attr(
        not(feature = "own-drawing"),
        expect(clippy::unused_self, reason = "uses self when own-drawing is enabled")
    )]
    pub(crate) fn follow_rendering(
        &self,
        #[cfg_attr(
            not(feature = "own-drawing"),
            expect(
                unused_variables,
                reason = "only own-drawing uses local rendering look"
            )
        )]
        rendering: &meridian_style::Rendering,
        #[cfg_attr(
            not(feature = "own-drawing"),
            expect(
                unused_variables,
                reason = "only own-drawing uses local rendering look"
            )
        )]
        glass: [f32; 4],
        #[cfg_attr(
            not(feature = "own-drawing"),
            expect(
                unused_variables,
                reason = "only own-drawing uses local rendering look"
            )
        )]
        choices: &meridian_style::Choices,
    ) {
        #[cfg(feature = "own-drawing")]
        if let Canvases::Own(drawing) = &self.0.globals.canvases
            && drawing.set_look(drawing::Look::of(rendering, glass, choices))
        {
            self.redraw_own(drawing);
        }
    }

    /// Calls `changed` each time events come that change what a surface
    /// was told, its size among them.
    pub fn on_change(&self, changed: impl Fn() + 'static) {
        self.0.changed.borrow_mut().push(Box::new(changed));
    }

    /// The displays Meridian has, as far as it has told.
    pub fn outputs(&self) -> Vec<Output> {
        self.0.heard.borrow().outputs.listed()
    }

    /// Calls `changed` with the outputs each time one comes, goes or
    /// changes.
    pub fn on_outputs(&self, changed: impl Fn(&[Output]) + 'static) {
        self.0.outputs_changed.borrow_mut().push(Box::new(changed));
    }

    /// Whether Caps Lock is on, as far as the seat told while a surface of
    /// the toolkit had the keyboard.
    pub fn caps_lock(&self) -> bool {
        self.0.heard.borrow().keys.caps_lock
    }

    /// Calls `changed` with whether Caps Lock is on each time it is turned
    /// on or off.
    pub fn on_caps_lock(&self, changed: impl Fn(bool) + 'static) {
        self.0
            .caps_lock_changed
            .borrow_mut()
            .push(Box::new(changed));
    }

    /// Calls `lost` each time the files this program last put on the
    /// clipboard leave it, as another program's copy takes their place.
    pub fn on_clipboard_files_lost(&self, lost: impl Fn() + 'static) {
        self.0
            .clipboard_files_lost
            .borrow_mut()
            .push(Box::new(lost));
    }

    /// Whether a seat has a touchscreen.
    pub fn touchscreen(&self) -> bool {
        !self.0.heard.borrow().touchscreens.is_empty()
    }

    pub(crate) fn has_pointer(&self) -> bool {
        !self.0.heard.borrow().pointers.is_empty()
    }

    /// Calls `changed` with whether there is a touchscreen each time the
    /// first comes or the last goes.
    pub fn on_touchscreen(&self, changed: impl Fn(bool) + 'static) {
        self.0
            .touchscreen_changed
            .borrow_mut()
            .push(Box::new(changed));
    }

    pub(crate) fn pressed(&self) -> Option<(WlSeat, u32)> {
        self.0.heard.borrow().pressed.clone()
    }

    pub(crate) fn key_serial(&self) -> Option<u32> {
        self.0.heard.borrow().keys.serial
    }

    pub(crate) fn last_input(&self) -> Option<(WlSeat, u32)> {
        let heard = self.0.heard.borrow();
        match (heard.pressed.clone(), heard.keys.serial) {
            // Serials wrap: the later of two is less than half the range on.
            (Some((seat, pressed)), Some(key)) => {
                let later = if key.wrapping_sub(pressed).cast_signed() > 0 {
                    key
                } else {
                    pressed
                };
                Some((seat, later))
            }
            (Some(pressed), None) => Some(pressed),
            (None, Some(key)) => heard.seats.first().map(|seat| (seat.clone(), key)),
            (None, None) => None,
        }
    }

    pub(crate) fn popup_grab(&self) -> Option<(WlSeat, u32)> {
        self.0.heard.borrow().grab_serial.clone()
    }

    /// The output named `name`, to put a surface on.
    pub fn output(&self, name: &str) -> Option<WlOutput> {
        self.0.heard.borrow().outputs.named(name)
    }

    /// The name of `output`, once the compositor told it.
    pub fn output_name(&self, output: &WlOutput) -> Option<String> {
        self.0.heard.borrow().outputs.name_of(output)
    }

    /// The current metadata of `output`, once the compositor told it.
    pub fn output_info(&self, output: &WlOutput) -> Option<Output> {
        self.0.heard.borrow().outputs.output_of(output)
    }

    /// The connection, for a program to bind what else it needs of the
    /// compositor on it, on a queue of its own.
    pub fn connection(&self) -> &Connection {
        &self.0.connection
    }

    /// The first seat, while there is one.
    pub fn seat(&self) -> Option<WlSeat> {
        self.0.heard.borrow().seats.first().cloned()
    }

    /// Calls `lost` once the compositor is gone, for a program that runs
    /// the main context itself to end.
    pub fn on_lost(&self, lost: impl Fn() + 'static) {
        self.0.lost_told.borrow_mut().push(Box::new(lost));
    }

    pub(crate) fn show_cursors(&self) {
        let seats = self.0.heard.borrow().seats.clone();
        let compositor = &self.0.globals.compositor;
        let shm = self.0.globals.shm.as_ref();
        let handle = &self.0.handle;
        for seat in &seats {
            seat::show_cursor(seat, compositor, shm, handle);
        }
        self.flush();
    }

    /// Rings the compositor's system bell for `surface` (or without a surface).
    pub fn ring_bell(&self, surface: Option<&WlSurface>) {
        let bell = self.0.heard.borrow().system_bell.clone();
        if let Some(bell) = bell {
            bell.ring(surface);
            self.flush();
        }
    }
}

#[cfg(test)]
mod tests;
