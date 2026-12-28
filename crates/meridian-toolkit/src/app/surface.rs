use std::{cell::Cell, collections::HashMap, hash::Hash, rc::Rc};

use meridian_style::{Choices, Style};
use wayland_client::protocol::wl_surface::WlSurface;

use crate::{
    IntoView,
    image::Pixels,
    lock::SessionLock,
    outputs::Output,
    surface::{CopyError, LayerOptions, WindowOptions, WindowState},
    view::{Key, Modifiers, Sink, View},
};
use meridian_motion::Spring;

pub(super) type OnBoundsRun = Rc<dyn Fn(Option<(u32, u32)>)>;
pub(super) type OnAppMenuActive<M> = Rc<dyn Fn(bool) -> M>;

pub(crate) struct AppMenuSurface<M> {
    pub(crate) snapshot: Vec<u8>,
    pub(crate) actions: HashMap<u32, Sink<M>>,
    pub(crate) modal_open: bool,
}

#[derive(Default)]
pub(super) struct SurfaceRuns {
    pub(super) close: Option<Rc<dyn Fn()>>,
    pub(super) state: Option<Rc<dyn Fn(WindowState)>>,
    pub(super) bounds: Option<OnBoundsRun>,
    pub(super) scale: Option<Rc<dyn Fn(f32)>>,
    pub(super) output_info: Option<Rc<dyn Fn(Option<Output>)>>,
    pub(super) app_menu_active: Option<Rc<dyn Fn(bool)>>,
    pub(super) made: Option<Box<dyn Fn(WlSurface)>>,
}

/// A surface showing `root`.
#[must_use]
pub struct Surface<M> {
    pub(super) key: Key,
    pub(super) role: Role,
    pub(super) root: View<M>,
    pub(super) fading: Option<Fading>,
    pub(super) shown: Option<M>,
    pub(super) gone: Option<M>,
    pub(super) output: Option<OnOutput<M>>,
    pub(super) output_info: Option<OnOutputInfo<M>>,
    pub(super) scale: Option<OnScale<M>>,
    pub(super) covered: Option<OnCovered<M>>,
    pub(super) behind: Option<OnBehind<M>>,
    pub(super) tint: Option<(u32, OnTint<M>)>,
    pub(super) made: Option<OnMade<M>>,
    pub(super) copied: Option<OnCopied<M>>,
    pub(super) close: Option<M>,
    pub(super) state: Option<OnState<M>>,
    pub(super) bounds: Option<OnBounds<M>>,
    pub(super) shortcuts: Option<OnTakenBack<M>>,
    pub(super) app_menu: Option<AppMenuSurface<M>>,
    pub(super) app_menu_active: Option<OnAppMenuActive<M>>,
    pub(super) app_menu_open: Option<Rc<Cell<Option<u32>>>>,
    pub(super) runs: SurfaceRuns,
    pub(super) hidden: bool,
    pub(super) style_override: Option<Rc<Style>>,
}

pub(super) type OnState<M> = Rc<dyn Fn(WindowState) -> M>;
pub(super) type OnBounds<M> = Rc<dyn Fn(Option<(u32, u32)>) -> M>;

pub(super) type OnTakenBack<M> = Rc<dyn Fn(Modifiers) -> M>;

pub(super) type OnCopied<M> = Rc<dyn Fn(Result<Pixels, CopyError>) -> M>;

pub(super) type OnOutput<M> = Rc<dyn Fn(String) -> M>;
pub(super) type OnOutputInfo<M> = Rc<dyn Fn(Option<Output>) -> M>;
pub(super) type OnScale<M> = Rc<dyn Fn(f32) -> M>;
pub(super) type OnCovered<M> = Rc<dyn Fn(bool) -> M>;
pub(super) type OnBehind<M> = Rc<dyn Fn(f32) -> M>;
pub(super) type OnTint<M> = Rc<dyn Fn(Option<meridian_style::Color>) -> M>;

type OnMade<M> = Box<dyn Fn(WlSurface) -> M>;

#[derive(Debug, Clone, Copy)]
pub(super) struct Fading {
    pub(super) spring: Spring,
    pub(super) coming: bool,
    pub(super) zoom: Option<f32>,
}

impl<M> Surface<M> {
    #[cfg(test)]
    pub(crate) fn into_root(self) -> View<M> {
        self.root
    }

    /// Fading in on `spring` as it first shows. A layer surface no longer
    /// described lets go of the keyboard, the pointer and fingers at once,
    /// and fades out on `spring` before it goes.
    pub fn fading(mut self, spring: Spring) -> Self {
        self.fading = Some(Fading {
            spring,
            coming: true,
            zoom: None,
        });
        self
    }

    /// Fading in on `spring` as it first shows, from `zoom` times its size,
    /// and out to it once no longer described, as [`Surface::fading`].
    pub fn zooming(mut self, spring: Spring, zoom: f32) -> Self {
        self.fading = Some(Fading {
            spring,
            coming: true,
            zoom: Some(zoom),
        });
        self
    }

    /// There at once as it first shows, and going as [`Surface::fading`]
    /// goes.
    pub fn fading_out(mut self, spring: Spring) -> Self {
        self.fading = Some(Fading {
            spring,
            coming: false,
            zoom: None,
        });
        self
    }

    /// Kept while `hidden`, showing nothing and taking no input, with its
    /// view drawn and what it shows asked for all the same: shown again,
    /// it is there complete at once. As it hides, a fading one fades out,
    /// and is told gone once out; it fades in again as it shows.
    pub fn hidden(mut self, hidden: bool) -> Self {
        self.hidden = hidden;
        self
    }

    /// Has the component told `message` once it is first drawn, for what
    /// is to change on it from how it first showed.
    pub fn on_shown(mut self, message: M) -> Self {
        self.shown = Some(message);
        self
    }

    /// Has the component told `message` once it is gone, no longer
    /// described: when it fades, after it faded out, by when the compositor
    /// has given the keyboard back to what had it.
    pub fn on_gone(mut self, message: M) -> Self {
        self.gone = Some(message);
        self
    }

    /// Has the component told what `made` makes of its Wayland surface,
    /// each time one is made for it: for what the compositor is told of
    /// a surface by protocols of its own.
    pub fn on_made(mut self, made: impl Fn(WlSurface) -> M + 'static) -> Self {
        self.made = Some(Box::new(made));
        self
    }

    /// Has the component told what `went` makes of the name of the
    /// output a layer surface shows on, each time it goes on another.
    pub fn on_output(mut self, went: impl Fn(String) -> M + 'static) -> Self {
        self.output = Some(Rc::new(went));
        self
    }

    /// Has the component told what `changed` makes of the window's active
    /// [`Output`], whenever it enters another output or that output changes.
    pub fn on_output_info(mut self, changed: impl Fn(Option<Output>) -> M + 'static) -> Self {
        self.output_info = Some(Rc::new(changed));
        self
    }

    /// Has the component told how many of its buffers' pixels a logical
    /// pixel of the surface is, once it shows and each time that changes.
    pub fn on_scale(mut self, changed: impl Fn(f32) -> M + 'static) -> Self {
        self.scale = Some(Rc::new(changed));
        self
    }

    /// Has the component told `message` when a window is asked to close,
    /// by the compositor or as the window it is a dialog of goes: it
    /// closes once no longer described.
    pub fn on_close(mut self, message: M) -> Self {
        self.close = Some(message);
        self
    }

    /// Has a window take every key, the compositor's shortcuts too, and its
    /// component told what `taken_back` makes of the modifiers held as the
    /// compositor takes them back, which it does on a shortcut of its own
    /// until the window is focused again.
    pub fn keeps_shortcuts(mut self, taken_back: impl Fn(Modifiers) -> M + 'static) -> Self {
        self.shortcuts = Some(Rc::new(taken_back));
        self
    }

    /// Has the component told what `changed` makes of how a window is,
    /// each time that changes.
    pub fn on_window_state(mut self, changed: impl Fn(WindowState) -> M + 'static) -> Self {
        self.state = Some(Rc::new(changed));
        self
    }

    pub(crate) fn on_close_run(mut self, run: Rc<dyn Fn()>) -> Self {
        self.runs.close = Some(run);
        self
    }

    pub(crate) fn on_window_bounds(
        mut self,
        changed: impl Fn(Option<(u32, u32)>) -> M + 'static,
    ) -> Self {
        self.bounds = Some(Rc::new(changed));
        self
    }

    pub(crate) fn on_window_state_run(mut self, run: impl Fn(WindowState) + 'static) -> Self {
        self.runs.state = Some(Rc::new(run));
        self
    }

    pub(crate) fn on_window_bounds_run(
        mut self,
        run: impl Fn(Option<(u32, u32)>) + 'static,
    ) -> Self {
        self.runs.bounds = Some(Rc::new(run));
        self
    }

    pub(crate) fn on_scale_run(mut self, run: impl Fn(f32) + 'static) -> Self {
        self.runs.scale = Some(Rc::new(run));
        self
    }

    pub(crate) fn on_output_info_run(mut self, run: impl Fn(Option<Output>) + 'static) -> Self {
        self.runs.output_info = Some(Rc::new(run));
        self
    }

    pub(crate) fn on_app_menu_active(mut self, changed: impl Fn(bool) -> M + 'static) -> Self {
        self.app_menu_active = Some(Rc::new(changed));
        self
    }

    pub(crate) fn on_app_menu_active_run(mut self, run: impl Fn(bool) + 'static) -> Self {
        self.runs.app_menu_active = Some(Rc::new(run));
        self
    }

    pub(crate) fn with_app_menu(mut self, menu: Option<AppMenuSurface<M>>) -> Self {
        self.app_menu = menu;
        self
    }

    pub(crate) fn with_app_menu_open(mut self, slot: Rc<Cell<Option<u32>>>) -> Self {
        self.app_menu_open = Some(slot);
        self
    }

    pub(crate) fn on_made_run(mut self, run: impl Fn(WlSurface) + 'static) -> Self {
        self.runs.made = Some(Box::new(run));
        self
    }

    pub(crate) fn with_style_override(mut self, style: Rc<Style>) -> Self {
        self.style_override = Some(style);
        self
    }
}

pub(crate) fn unfocused_app_style(choices: Choices) -> Option<Rc<Style>> {
    (choices.app && choices.glass_apps && choices.glass_apps_active_only).then(|| {
        Rc::new(Style::new(Choices {
            glass_apps: false,
            ..choices
        }))
    })
}

pub(super) enum Role {
    Layer(LayerOptions),
    Lock(SessionLock, String),
    Copy((u32, u32), u32),
    Window(WindowOptions),
}

/// A layer surface placed as `options` say, known among the component's
/// others by `key`. A size of 0 along an axis it is not stretched along
/// takes the room its view takes.
pub fn layer<M>(key: impl Hash, options: LayerOptions, root: impl IntoView<M>) -> Surface<M> {
    let root = root.into();
    Surface {
        key: Key::of(key),
        role: Role::Layer(options),
        root,
        fading: None,
        shown: None,
        gone: None,
        output: None,
        output_info: None,
        scale: None,
        covered: None,
        behind: None,
        tint: None,
        made: None,
        copied: None,
        close: None,
        state: None,
        bounds: None,
        shortcuts: None,
        app_menu: None,
        app_menu_active: None,
        app_menu_open: None,
        runs: SurfaceRuns::default(),
        hidden: false,
        style_override: None,
    }
}

/// A surface never shown, drawing `root` at `size` in logical pixels and
/// copied once at `scale` into what the component is told by `copied`:
/// pixels, or why there are none. It is copied once it is drawn with the
/// pictures it shows read, and once only for as long as it is described
/// at that size and scale.
pub fn copy<M>(
    key: impl Hash,
    size: (u32, u32),
    scale: f64,
    root: impl IntoView<M>,
    copied: impl Fn(Result<Pixels, CopyError>) -> M + 'static,
) -> Surface<M> {
    let root = root.into();
    let scale = (scale * 120.0).round().max(1.0) as u32;
    Surface {
        key: Key::of(key),
        role: Role::Copy(size, scale),
        root,
        fading: None,
        shown: None,
        gone: None,
        output: None,
        output_info: None,
        scale: None,
        covered: None,
        behind: None,
        tint: None,
        made: None,
        copied: Some(Rc::new(copied)),
        close: None,
        state: None,
        bounds: None,
        shortcuts: None,
        app_menu: None,
        app_menu_active: None,
        app_menu_open: None,
        runs: SurfaceRuns::default(),
        hidden: false,
        style_override: None,
    }
}

#[cfg(any(test, feature = "testing"))]
pub(crate) struct LaidSurface<M> {
    pub(crate) key: Key,
    pub(crate) size: Option<(f32, f32)>,
    pub(crate) title: Option<String>,
    pub(crate) window_options: Option<WindowOptions>,
    pub(crate) view: View<M>,
    pub(crate) app_menu: Option<AppMenuSurface<M>>,
    pub(crate) app_menu_open: Option<Rc<Cell<Option<u32>>>>,
}

impl<M: 'static> Surface<M> {
    #[cfg(any(test, feature = "testing"))]
    pub(crate) fn laid_out(mut self, style: &Style) -> LaidSurface<M> {
        self.in_style(style);
        let (size, title, window_options) = match &self.role {
            Role::Layer(options) => (options.size, None, None),
            Role::Window(options) => (
                options.size,
                Some(options.title.clone()),
                Some(options.clone()),
            ),
            Role::Copy(size, _) => (*size, None, None),
            Role::Lock(..) => ((0, 0), None, None),
        };
        let size = (size.0 > 0 && size.1 > 0).then_some((size.0 as f32, size.1 as f32));
        LaidSurface {
            key: self.key,
            size,
            title,
            window_options,
            view: self.root,
            app_menu: self.app_menu,
            app_menu_open: self.app_menu_open,
        }
    }

    pub(super) fn in_style(&mut self, style: &Style) {
        let style = self.style_override.as_deref().copied().unwrap_or(*style);
        self.apply_style(&style, false);
    }

    pub(super) fn in_style_defer_popovers(&mut self, style: &Style) {
        self.apply_style(style, true);
    }

    fn apply_style(&mut self, style: &Style, defer_popovers: bool) {
        if defer_popovers {
            self.root.in_style_defer_popovers(style);
        } else {
            self.root.in_style(style);
        }
        if let Role::Window(_) = self.role {
            let look = self.root.look_mut();
            if look.fill.is_none() && look.glass.is_none() {
                look.fill = Some(style.dialog.background.into());
            }
            look.foreground
                .get_or_insert(style.dialog.foreground.into());
        }
    }
}

/// A window as `options` say, known among the component's others by
/// `key`. Meridian frames it, draws its shadow and rounds its corners; its
/// view draws the rest. Dragged where nothing in its view takes the press,
/// nor a text field is, it moves. It is filled in the window's color
/// unless its view has a fill or glass of its own.
pub fn window<M>(key: impl Hash, options: WindowOptions, root: impl IntoView<M>) -> Surface<M> {
    window_keyed(Key::of(key), options, root)
}

pub(crate) fn window_keyed<M>(
    key: Key,
    options: WindowOptions,
    root: impl IntoView<M>,
) -> Surface<M> {
    let mut root = root.into();
    root.handlers_mut().backdrop = true;
    Surface {
        key,
        role: Role::Window(options),
        root,
        fading: None,
        shown: None,
        gone: None,
        output: None,
        output_info: None,
        scale: None,
        covered: None,
        behind: None,
        tint: None,
        made: None,
        copied: None,
        close: None,
        state: None,
        bounds: None,
        shortcuts: None,
        app_menu: None,
        app_menu_active: None,
        app_menu_open: None,
        runs: SurfaceRuns::default(),
        hidden: false,
        style_override: None,
    }
}

/// The surface of `lock` on the output named `output`, covering it: shown
/// once the lock holds, and gone once it is let go of. Views on it show no
/// popovers, as nothing can be shown over a lock.
pub fn lock_surface<M>(
    lock: &SessionLock,
    output: impl Into<String>,
    root: impl IntoView<M>,
) -> Surface<M> {
    let root = root.into();
    let output = output.into();
    Surface {
        key: Key::of(&output),
        role: Role::Lock(lock.clone(), output),
        root,
        fading: None,
        shown: None,
        gone: None,
        output: None,
        output_info: None,
        scale: None,
        covered: None,
        behind: None,
        tint: None,
        made: None,
        copied: None,
        close: None,
        state: None,
        bounds: None,
        shortcuts: None,
        app_menu: None,
        app_menu_active: None,
        app_menu_open: None,
        runs: SurfaceRuns::default(),
        hidden: false,
        style_override: None,
    }
}

impl<M> crate::meridian::LayerEvents<M> for Surface<M> {
    fn on_covered(mut self, covered: impl Fn(bool) -> M + 'static) -> Self {
        self.covered = Some(Rc::new(covered));
        self
    }

    fn on_behind(mut self, behind: impl Fn(f32) -> M + 'static) -> Self {
        self.behind = Some(Rc::new(behind));
        self
    }

    fn on_tint(
        mut self,
        below: u32,
        tint: impl Fn(Option<meridian_style::Color>) -> M + 'static,
    ) -> Self {
        self.tint = Some((below, Rc::new(tint)));
        self
    }
}
