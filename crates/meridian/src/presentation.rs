//! presentation-time: when what a surface committed was shown, told to the
//! clients that ask, as the display flips to the frame that holds it.

use std::{collections::VecDeque, time::Duration};

use wayland_server::{
    Client, DataInit, DisplayHandle, New, Resource, Weak, backend::ObjectId,
    protocol::wl_surface::WlSurface,
};

use crate::{
    clock,
    compositor::{
        Cacheable, SurfaceData, TraversalAction, with_states, with_surface_tree_downward,
    },
    dispatch::{Binds, Requests},
    outputs::{Output, WeakOutput},
    protocols::presentation_time::{
        wp_presentation::{self, WpPresentation},
        wp_presentation_feedback::{self, Kind, WpPresentationFeedback},
    },
    state::State,
};

const VERSION: u32 = 3;
const VARIABLE_SINCE: u32 = 2;
/// The version from which a presentation is told as aligned to a fixed
/// refresh rate, or as timed by the surface's own updates.
const RATE_SINCE: u32 = 3;

pub fn create_global(display: &DisplayHandle) {
    display.create_global::<State, WpPresentation, _>(VERSION, Presentation);
}

/// How a display refreshes: every period, or at most that often.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refresh {
    Fixed(Duration),
    Variable(Duration),
}

#[derive(Debug, Default)]
pub(crate) struct Feedbacks(VecDeque<WpPresentationFeedback>);

impl Cacheable for Feedbacks {
    fn commit(&mut self) -> Self {
        Self(std::mem::take(&mut self.0))
    }

    /// An update not yet shown when a newer one comes is never shown, so
    /// what was asked of it is discarded, whether the newer asks or not.
    fn merge_into(mut self, into: &mut Self) {
        for feedback in std::mem::replace(&mut into.0, std::mem::take(&mut self.0)) {
            feedback.discarded();
        }
    }
}

impl Drop for Feedbacks {
    fn drop(&mut self) {
        for feedback in self.0.drain(..) {
            feedback.discarded();
        }
    }
}

pub(crate) fn asked(states: &SurfaceData) -> bool {
    !states
        .cached_state
        .get::<Feedbacks>()
        .current()
        .0
        .is_empty()
}

/// What the surfaces drawn into a frame for an output asked to hear of
/// it, until the display shows it.
#[derive(Debug)]
pub struct Presented {
    output: WeakOutput,
    pacing: Option<ObjectId>,
    taken: Vec<Taken>,
}

#[derive(Debug)]
struct Taken {
    surface: Weak<WlSurface>,
    feedback: WpPresentationFeedback,
    paces: bool,
}

impl Presented {
    pub fn new(output: &Output) -> Self {
        Self {
            output: output.downgrade(),
            pacing: None,
            taken: Vec::new(),
        }
    }

    /// Has the updates of `root`'s tree, taken after, told as what the
    /// display's refresh follows where it varies.
    pub fn paced_by(&mut self, root: &WlSurface) {
        self.pacing = Some(root.id());
    }

    /// Takes what the surfaces of `root`'s tree asked to hear of their
    /// updates as they stand.
    pub fn take(&mut self, root: &WlSurface) {
        let paces = self.pacing.as_ref() == Some(&root.id());
        with_surface_tree_downward(
            root,
            &(),
            |_, _, ()| TraversalAction::DoChildren(()),
            |surface, states, ()| {
                let mut feedbacks = states.cached_state.get::<Feedbacks>();
                let taken = std::mem::take(&mut feedbacks.current().0);
                self.taken.extend(taken.into_iter().map(|feedback| Taken {
                    surface: surface.downgrade(),
                    feedback,
                    paces,
                }));
            },
            |_, _, ()| true,
        );
    }

    /// Tells that the frame was shown at `time` on the monotonic clock,
    /// at refresh `sequence` of the display.
    pub fn presented(mut self, time: Duration, refresh: Refresh, sequence: u64, flags: Kind) {
        let Some(output) = self.output.upgrade() else {
            return;
        };
        let (seconds, nanoseconds) = (time.as_secs(), time.subsec_nanos());
        for Taken {
            surface,
            feedback,
            paces,
        } in self.taken.drain(..)
        {
            // What a surface destroyed meanwhile committed was never shown.
            let Some(client) = surface.upgrade().ok().and_then(|surface| surface.client()) else {
                feedback.discarded();
                continue;
            };
            for bound in output.client_outputs(&client) {
                feedback.sync_output(&bound);
            }
            let period = told_period(refresh, paces, feedback.version());
            feedback.presented(
                (seconds >> 32) as u32,
                seconds as u32,
                nanoseconds,
                u32::try_from(period.as_nanos()).unwrap_or(u32::MAX),
                (sequence >> 32) as u32,
                sequence as u32,
                flags | rate(refresh, flags, paces, feedback.version()),
            );
        }
    }
}

impl Presented {
    /// Tells that the frame will never be shown.
    pub fn discarded(mut self) {
        for taken in self.taken.drain(..) {
            taken.feedback.discarded();
        }
    }
}

impl Drop for Presented {
    fn drop(&mut self) {
        for taken in self.taken.drain(..) {
            taken.feedback.discarded();
        }
    }
}

fn told_period(refresh: Refresh, paces: bool, version: u32) -> Duration {
    match refresh {
        Refresh::Fixed(period) => period,
        Refresh::Variable(period) if !paces && version >= VARIABLE_SINCE => period,
        Refresh::Variable(_) => Duration::ZERO,
    }
}

fn rate(refresh: Refresh, flags: Kind, paces: bool, version: u32) -> Kind {
    if version < RATE_SINCE || !flags.contains(Kind::Vsync) {
        return Kind::empty();
    }
    match refresh {
        Refresh::Fixed(period) if !period.is_zero() => Kind::FixedRate,
        Refresh::Variable(period) if paces && !period.is_zero() => Kind::VariableRate,
        Refresh::Fixed(_) | Refresh::Variable(_) => Kind::empty(),
    }
}

#[derive(Debug)]
struct Presentation;

impl Binds<WpPresentation> for Presentation {
    fn bind(
        &self,
        _state: &mut State,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<WpPresentation>,
        data_init: &mut DataInit<'_, State>,
    ) {
        data_init
            .init(resource, Presentation)
            .clock_id(clock::ID as u32);
    }

    fn can_view(&self, _client: &Client) -> bool {
        true
    }
}

// Covers deep swapchains while bounding pending presentation callbacks per surface.
const MAX_PENDING_FEEDBACKS: usize = 64;

impl Requests<WpPresentation> for Presentation {
    fn request(
        &self,
        _state: &mut State,
        _client: &Client,
        _resource: &WpPresentation,
        request: wp_presentation::Request,
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        let wp_presentation::Request::Feedback { surface, callback } = request else {
            return;
        };
        let feedback = data_init.init(callback, Asked);
        // Evict the oldest initialized feedback because sending a destructor event on
        // the new callback inside its request precedes wayland-backend object registration.
        let evicted = with_states(&surface, |states| {
            let mut feedbacks = states.cached_state.get::<Feedbacks>();
            let pending = &mut feedbacks.pending().0;
            let evicted = if pending.len() >= MAX_PENDING_FEEDBACKS {
                pending.pop_front()
            } else {
                None
            };
            pending.push_back(feedback);
            evicted
        });
        if let Some(evicted) = evicted {
            evicted.discarded();
        }
    }
}

#[derive(Debug)]
struct Asked;

impl Requests<WpPresentationFeedback> for Asked {
    fn request(
        &self,
        _state: &mut State,
        _client: &Client,
        _resource: &WpPresentationFeedback,
        _request: wp_presentation_feedback::Request,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
    }
}

#[cfg(test)]
mod tests;
