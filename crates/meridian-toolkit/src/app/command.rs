use super::{Component, Runtime, Shell, Shown, State};
use crate::{
    sender::Command,
    surface::{Showing, WindowSurface},
    view::Key,
};

#[derive(Clone, Copy, Default)]
pub(super) struct CommandOutcome {
    pub(super) flush: bool,
    pub(super) again: bool,
}

impl CommandOutcome {
    fn merge(&mut self, other: Self) {
        self.flush |= other.flush;
        self.again |= other.again;
    }

    fn flush(flush: bool) -> Self {
        Self {
            flush,
            again: false,
        }
    }
}

impl<C: Component + 'static> Runtime<C> {
    pub(super) fn apply_resize_commands(&self, state: &mut State<C>) -> bool {
        let mut resizes = Vec::new();
        self.sender
            .asks()
            .commands
            .borrow_mut()
            .retain(|command| match command {
                Command::Resize(width, height) => {
                    resizes.push((None, *width, *height));
                    false
                }
                Command::ResizeWindow(key, width, height) => {
                    resizes.push((Some(*key), *width, *height));
                    false
                }
                _ => true,
            });
        let mut applied = false;
        for (target, width, height) in resizes {
            applied |= apply_window_resize(state, target, width, height);
        }
        applied
    }

    pub(super) fn command(&self, state: &mut State<C>) -> CommandOutcome {
        let mut outcome = CommandOutcome::default();
        let commands = std::mem::take(&mut *self.sender.asks().commands.borrow_mut());
        for command in commands {
            outcome.merge(self.apply_command(state, command));
        }
        outcome
    }

    fn apply_command(&self, state: &mut State<C>, command: Command) -> CommandOutcome {
        match command {
            Command::Resize(width, height) => {
                CommandOutcome::flush(apply_window_resize(state, None, width, height))
            }
            Command::ResizeWindow(key, width, height) => {
                CommandOutcome::flush(apply_window_resize(state, Some(key), width, height))
            }
            Command::Focus(key, typing) => {
                let found = state
                    .shown
                    .iter_mut()
                    .filter(|shown| shown.leaving.is_none())
                    .any(|shown| shown.root.ask_focus_keyed(key, typing));
                if !found {
                    tracing::debug!("no view keyed {key:?} to focus");
                }
                CommandOutcome::default()
            }
            Command::Reveal(key, centered) => {
                let found = state
                    .shown
                    .iter_mut()
                    .filter(|shown| shown.leaving.is_none())
                    .any(|shown| shown.root.reveal_keyed(key, centered));
                if !found {
                    tracing::debug!("no view keyed {key:?} to bring into sight");
                }
                CommandOutcome::default()
            }
            Command::Open(uri) => {
                let not_opened = self.sender.asks().not_opened.borrow().clone();
                Command::open(&self.display, &uri, not_opened);
                CommandOutcome::default()
            }
            Command::OpenIn(app_id, uri) => {
                let not_opened = self.sender.asks().not_opened.borrow().clone();
                Command::open_in(&self.display, &app_id, &uri, not_opened);
                CommandOutcome::default()
            }
            Command::CopyText(text) => {
                self.display.copy(text);
                CommandOutcome::default()
            }
            Command::CopyImage(image) => {
                self.display.copy_image(image.mime, image.bytes);
                CommandOutcome::default()
            }
            Command::ReadClipboardText(done) => {
                self.display.read_clipboard_text(done);
                CommandOutcome::default()
            }
            Command::ReadClipboardImage(done) => {
                self.display.read_clipboard_image(done);
                CommandOutcome::default()
            }
            Command::ReadClipboardFiles(done) => {
                self.display.read_clipboard_files(done);
                CommandOutcome::default()
            }
            other => self.apply_window_command(state, other),
        }
    }

    fn apply_window_command(&self, state: &mut State<C>, command: Command) -> CommandOutcome {
        match command {
            Command::CarryWindow(key) => {
                let window = window_for(&state.shown, Some(key));
                let carrying = state.carrying.last_mut().filter(|carrying| {
                    carrying.lifted.carries_windows() && !carrying.lifted.ended()
                });
                if let (Some(window), Some(carrying)) = (window, carrying) {
                    let (x, y) = carrying.lifting.from;
                    carrying
                        .lifted
                        .carry(window.toplevel(), (x.round() as i32, y.round() as i32));
                    carrying.carried_window = Some(key);
                    return CommandOutcome::flush(true);
                }
                CommandOutcome::default()
            }
            Command::Fullscreen(fullscreen) => {
                if let Some(window) = window_for(&state.shown, None) {
                    window.set_fullscreen(fullscreen);
                    CommandOutcome::flush(true)
                } else {
                    tracing::warn!("a component has no window to make fullscreen");
                    CommandOutcome::default()
                }
            }
            Command::LockPointer(target) => {
                let flush = window_for(&state.shown, target).is_some_and(|w| {
                    w.lock_pointer();
                    true
                });
                CommandOutcome::flush(flush)
            }
            Command::UnlockPointer(target) => {
                if let Some(window) = window_for(&state.shown, target) {
                    let released = window.unlock_pointer();
                    return CommandOutcome {
                        flush: true,
                        again: released,
                    };
                }
                CommandOutcome::default()
            }
            Command::Bell => {
                let surface = window_for(&state.shown, None).map(Showing::wl_surface);
                self.display.ring_bell(surface);
                CommandOutcome::default()
            }
            Command::Activate(token) => {
                if let Some(window) = window_for(&state.shown, None) {
                    self.display
                        .activate((!token.is_empty()).then_some(token), window.wl_surface());
                }
                CommandOutcome::default()
            }
            Command::ActivateWindow(key, token) => {
                if let Some(window) = window_for(&state.shown, Some(key)) {
                    self.display
                        .activate((!token.is_empty()).then_some(token), window.wl_surface());
                }
                CommandOutcome::default()
            }
            _ => CommandOutcome::default(),
        }
    }
}

fn apply_window_resize<C: Component>(
    state: &mut State<C>,
    target: Option<Key>,
    width: u32,
    height: u32,
) -> bool {
    let shown = state
        .shown
        .iter_mut()
        .filter(|shown| shown.leaving.is_none())
        .find(|shown| {
            matches!(shown.surface, Shell::Window { .. })
                && target.is_none_or(|key| shown.key == key)
        });
    if let Some(shown) = shown {
        shown.request_window_resize(width, height)
    } else {
        if let Some(key) = target {
            tracing::debug!("no window keyed {key:?} to resize");
        } else {
            tracing::debug!("a component has no window to resize");
        }
        false
    }
}

fn window_for<M>(shown: &[Shown<M>], target: Option<Key>) -> Option<&WindowSurface> {
    shown
        .iter()
        .filter(|shown| shown.leaving.is_none())
        .find_map(|shown| match &shown.surface {
            Shell::Window { surface, .. } if target.is_none_or(|key| shown.key == key) => {
                Some(&**surface)
            }
            _ => None,
        })
}
