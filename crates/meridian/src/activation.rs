//! xdg-activation: tokens a client hands another so that a window of the
//! other comes forward. Only input to the window with the keyboard, or the
//! newest press when it went to a surface that takes no keyboard (a bar, a
//! dock), earns a token that moves the focus; a window cannot take the
//! focus by itself, only ask for attention.

use std::{
    collections::VecDeque,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use wayland_protocols::xdg::activation::v1::server::{
    xdg_activation_token_v1::{self, XdgActivationTokenV1},
    xdg_activation_v1::{self, XdgActivationV1},
};
use wayland_server::{
    Client, DataInit, DisplayHandle, New, Resource, backend::ClientId,
    protocol::wl_surface::WlSurface,
};

use crate::{
    dispatch::{Binds, Requests},
    seat::serials,
    security::unguessable_name,
    serial::Serial,
    state::State,
    window::WindowId,
};

const VERSION: u32 = 1;
pub(crate) const TOKEN_LIFETIME: Duration = Duration::from_secs(10);
/// How long a desktop layer press (a panel, dock, desktop surface, or its
/// menu) grants focus to an app that activates without a forwarded token;
/// 2 s covers D-Bus delivery and slow app wakeup while expiring quickly when
/// an action raises no window.
const LAYER_GRANT_LIFETIME: Duration = Duration::from_secs(2);
const KEPT: usize = 64;

pub fn create_global(display: &DisplayHandle) {
    display.create_global::<State, XdgActivationV1, _>(VERSION, Activation);
}

/// The tokens given out and not used yet.
#[derive(Debug, Default)]
pub struct Tokens {
    given: VecDeque<Token>,
    last_layer_press: Option<LayerPress>,
}

#[derive(Debug)]
struct LayerPress {
    serial: Serial,
    client: ClientId,
    made: Instant,
    focused: Option<WindowId>,
    implicit: bool,
}

#[derive(Debug)]
struct Token {
    name: String,
    made: Instant,
    for_input: bool,
    had_serial: bool,
    serial_sent: bool,
    requester: Option<ClientId>,
    layer_press: Option<Serial>,
    app_id: Option<String>,
}

impl Token {
    fn can_claim_layer_grant(&self, surface: &WlSurface) -> bool {
        if self.made.elapsed() >= TOKEN_LIFETIME {
            return false;
        }
        if !self.had_serial {
            return true;
        }
        self.serial_sent
            && self.requester.is_some()
            && self.requester == surface.client().map(|client| client.id())
    }
}

impl State {
    /// Whether `serial`, which `token`'s client sent with it, is of input
    /// since the keyboard last moved: to the window with the keyboard, or
    /// the newest press, on a surface of the client.
    fn for_input(&self, token: &XdgActivationTokenV1, serial: Serial) -> bool {
        let keyboard = &self.seat.keyboard;
        let ours = |surface: &WlSurface| surface.id().same_client_as(&token.id());
        let since_entered = keyboard
            .last_focus_change()
            .is_none_or(|entered| serial.is_no_older_than(entered));
        let focused = keyboard.current_focus().is_some_and(ours);
        let pressed = self
            .newest_press()
            .is_some_and(|(pressed, surface)| pressed == serial && ours(surface));
        since_entered && (focused || pressed) && serials::sent(token, serial)
    }

    fn is_layer_surface(&self, surface: &WlSurface) -> bool {
        self.layer_of(surface).is_some()
            || crate::xdg::popup_of(surface)
                .and_then(|popup| popup.root())
                .is_some_and(|root| self.layer_of(&root).is_some())
    }

    pub(crate) fn note_layer_press(&mut self, surface: &WlSurface, serial: Serial) {
        if self.locked() || !self.is_layer_surface(surface) {
            self.protocols.activation.last_layer_press = None;
            return;
        }
        let focused = self.focused();
        self.protocols.activation.last_layer_press = surface.client().map(|client| LayerPress {
            serial,
            client: client.id(),
            made: Instant::now(),
            focused,
            implicit: true,
        });
    }

    pub(crate) fn clear_layer_press(&mut self) {
        self.protocols.activation.last_layer_press = None;
    }

    fn recorded_layer_press(&self, token: &XdgActivationTokenV1, serial: Serial) -> bool {
        let Some(client) = token.client() else {
            return false;
        };
        self.protocols
            .activation
            .last_layer_press
            .as_ref()
            .is_some_and(|press| press.serial == serial && press.client == client.id())
    }

    fn layer_press(&self, token: &XdgActivationTokenV1, serial: Serial) -> Option<Serial> {
        let ours = |surface: &WlSurface| surface.id().same_client_as(&token.id());
        let from_layer = |surface: &WlSurface| ours(surface) && self.is_layer_surface(surface);
        let pressed = self.newest_press().is_some_and(|(pressed, surface)| {
            pressed == serial && (from_layer(surface) || self.recorded_layer_press(token, serial))
        });
        let focused = self.seat.keyboard.current_focus().is_some_and(from_layer);
        (pressed || focused).then_some(serial)
    }

    pub(crate) fn take_layer_grant(&mut self, id: WindowId) -> bool {
        if self.locked() {
            return false;
        }
        let window_app = self
            .shell
            .window(id)
            .map(crate::window::Window::app_id)
            .unwrap_or_default();
        let newest = self.newest_press().map(|(serial, _)| serial);
        let last_enter = self.seat.keyboard.last_focus_change();
        let fresh_layer_serial = |serial: Serial| {
            newest == Some(serial)
                && last_enter.is_none_or(|entered| serial.is_no_older_than(entered))
        };
        let tokens = &mut self.protocols.activation.given;
        if let Some(at) = tokens.iter().rposition(|token| {
            token.for_input
                && token.made.elapsed() < LAYER_GRANT_LIFETIME
                && token
                    .app_id
                    .as_deref()
                    .is_none_or(|wanted| crate::autostart::matches_name(&window_app, wanted))
                && token.layer_press.is_some_and(fresh_layer_serial)
        }) {
            if let Some(token) = tokens.remove(at) {
                self.complete_activation_launch(&token.name, Instant::now());
            }
            return true;
        }
        let focused = self.focused();
        let Some(press) = self.protocols.activation.last_layer_press.as_mut() else {
            return false;
        };
        if !press.implicit
            || press.focused != focused
            || press.made.elapsed() >= LAYER_GRANT_LIFETIME
            || !fresh_layer_serial(press.serial)
        {
            return false;
        }
        press.implicit = false;
        true
    }

    pub(crate) fn activate_window(&mut self, id: WindowId) {
        if self.locked() {
            return;
        }
        if self.overview_active() {
            self.close_overview(Some(id));
        } else {
            self.focus(Some(id));
        }
    }

    fn activate(&mut self, name: &str, surface: &WlSurface) {
        let tokens = &mut self.protocols.activation.given;
        let token = tokens
            .iter()
            .position(|token| token.name == name)
            .map(|at| tokens.remove(at).expect("the token found"));
        if token.is_some() {
            self.complete_activation_launch(name, Instant::now());
        }
        // A window not mapped yet takes the focus when it maps anyway.
        let Some(id) = self
            .shell
            .window_by_surface(surface)
            .filter(|window| window.mapped)
            .map(|window| window.id)
        else {
            return;
        };
        if self.locked() {
            if token.is_some() {
                self.want_attention(id);
            }
            return;
        }
        match token {
            Some(token) if token.for_input && token.made.elapsed() < TOKEN_LIFETIME => {
                self.activate_window(id);
            }
            Some(token) if token.can_claim_layer_grant(surface) => {
                if self.take_layer_grant(id) {
                    self.activate_window(id);
                } else {
                    self.want_attention(id);
                }
            }
            Some(_) => self.want_attention(id),
            None if name.is_empty() && self.take_layer_grant(id) => {
                self.activate_window(id);
            }
            None => {}
        }
    }
}

#[derive(Debug)]
struct Activation;

impl Binds<XdgActivationV1> for Activation {
    fn bind(
        &self,
        _state: &mut State,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<XdgActivationV1>,
        data_init: &mut DataInit<'_, State>,
    ) {
        data_init.init(resource, Activation);
    }

    fn can_view(&self, _client: &Client) -> bool {
        true
    }
}

impl Requests<XdgActivationV1> for Activation {
    fn request(
        &self,
        state: &mut State,
        _client: &Client,
        _resource: &XdgActivationV1,
        request: xdg_activation_v1::Request,
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        match request {
            xdg_activation_v1::Request::GetActivationToken { id } => {
                data_init.init(id, Asking::default());
            }
            xdg_activation_v1::Request::Activate { token, surface } => {
                state.activate(&token, &surface);
            }
            _ => {}
        }
    }
}

#[derive(Debug, Default)]
struct Asking {
    serial: Mutex<Option<Serial>>,
    app_id: Mutex<Option<String>>,
    given: AtomicBool,
}

impl Requests<XdgActivationTokenV1> for Asking {
    fn request(
        &self,
        state: &mut State,
        _client: &Client,
        resource: &XdgActivationTokenV1,
        request: xdg_activation_token_v1::Request,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        if matches!(request, xdg_activation_token_v1::Request::Destroy) {
            return;
        }
        if self.given.load(Ordering::Relaxed) {
            resource.post_error(
                xdg_activation_token_v1::Error::AlreadyUsed,
                "the token was already given",
            );
            return;
        }
        match request {
            xdg_activation_token_v1::Request::SetSerial { serial, .. } => {
                *self.serial.lock().expect("the token's serial") = Some(Serial::from(serial));
            }
            xdg_activation_token_v1::Request::SetAppId { app_id } => {
                *self.app_id.lock().expect("the token's app_id") =
                    (!app_id.is_empty()).then_some(app_id);
            }
            xdg_activation_token_v1::Request::Commit => {
                self.given.store(true, Ordering::Relaxed);
                let serial = *self.serial.lock().expect("the token's serial");
                let app_id = self.app_id.lock().expect("the token's app_id").clone();
                let serial_sent = serial.is_some_and(|serial| serials::sent(resource, serial));
                let for_input = serial.is_some_and(|serial| state.for_input(resource, serial));
                let layer_press = for_input
                    .then_some(serial)
                    .flatten()
                    .and_then(|serial| state.layer_press(resource, serial));
                if let Some(press_serial) = layer_press
                    && let Some(recorded) = state.protocols.activation.last_layer_press.as_mut()
                    && (recorded.serial == press_serial
                        || resource
                            .client()
                            .is_some_and(|client| recorded.client == client.id()))
                {
                    recorded.implicit = false;
                }
                if !state.locked()
                    && for_input
                    && let Some(app_id) = app_id.as_deref()
                {
                    state.autostart_activated_app(app_id);
                }
                let now = Instant::now();
                let name = unguessable_name();
                if !state.locked() && for_input {
                    state.begin_activation_launch(name.clone(), app_id.clone(), now);
                }
                let tokens = &mut state.protocols.activation.given;
                if tokens.len() == KEPT {
                    tokens.pop_front();
                }
                tokens.push_back(Token {
                    name: name.clone(),
                    made: now,
                    for_input,
                    had_serial: serial.is_some(),
                    serial_sent,
                    requester: resource.client().map(|client| client.id()),
                    layer_press,
                    app_id,
                });
                resource.done(name);
            }
            // The surface asking for it says nothing the serial does not, nor
            // does the app it is for.
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests;
