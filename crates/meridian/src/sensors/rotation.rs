//! The built-in display turning with the device: unless the rotation lock
//! holds it, it follows the orientation the accelerometer tells through
//! iio-sensor-proxy on the system bus. The picture from
//! before it turns is held over it and fades into the turned one, and
//! fingers on the touchscreen turn with it. While the rotation lock holds
//! it, the device turning offers a button that turns it once.

mod button;

use tracing::{debug, info, warn};
use zbus::OwnedVariant;

pub use self::button::{ICON, ICON_NAME, RotateButton, SIZE};
use super::Asked;
use crate::{
    geometry::{Logical, Point, Size, Transform},
    outputs::{Change, Output, Setting},
    state::State,
};

/// Which side of the device is up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Orientation {
    Normal,
    BottomUp,
    LeftUp,
    RightUp,
}

impl Orientation {
    fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "normal" => Self::Normal,
            "bottom-up" => Self::BottomUp,
            "left-up" => Self::LeftUp,
            "right-up" => Self::RightUp,
            _ => return None,
        })
    }

    fn transform(self) -> Transform {
        match self {
            Self::Normal => Transform::Normal,
            Self::BottomUp => Transform::_180,
            Self::LeftUp => Transform::_90,
            Self::RightUp => Transform::_270,
        }
    }
}

pub(super) fn orientation_of(told: &OwnedVariant) -> Option<Orientation> {
    let told: &str = told.downcast_ref().ok()?;
    Orientation::parse(told)
}

#[derive(Debug, Default)]
pub(super) struct Rotation {
    orientation: Option<Orientation>,
    pub(super) claimed: bool,
}

/// Where a finger at `(x, y)` across a touchscreen, each from 0 to 1 along
/// its own sides, is on a display `size` big turned by `transform`.
pub fn touched_on(
    transform: Transform,
    (x, y): (f64, f64),
    size: Size<i32, Logical>,
) -> Point<f64, Logical> {
    let (x, y) = (x.clamp(0.0, 1.0), y.clamp(0.0, 1.0));
    let (x, y) = match transform {
        Transform::Normal => (x, y),
        Transform::_90 => (1.0 - y, x),
        Transform::_180 => (1.0 - x, 1.0 - y),
        Transform::_270 => (y, 1.0 - x),
        Transform::Flipped => (1.0 - x, y),
        Transform::Flipped90 => (y, x),
        Transform::Flipped180 => (x, 1.0 - y),
        Transform::Flipped270 => (1.0 - y, 1.0 - x),
    };
    (x * f64::from(size.w), y * f64::from(size.h)).into()
}

impl State {
    pub(super) fn initial_orientation_told(&mut self, orientation: Orientation) {
        debug!("the device starts {orientation:?}");
        self.touch.sensors.rotation.orientation = Some(orientation);
        if self.shell.desktop.behaviour.rotation_locked {
            return;
        }
        let Some(output) = self.turning_output() else {
            return;
        };
        // No frame has been shown yet, so skip the rotation crossfade snapshot.
        self.apply_display_transform(&output, orientation.transform(), false);
    }

    pub(super) fn orientation_told(&mut self, orientation: Option<Orientation>) {
        debug!("the device is {orientation:?}");
        let before = std::mem::replace(&mut self.touch.sensors.rotation.orientation, orientation);
        self.reconsider_rotation();
        if self.shell.desktop.behaviour.rotation_locked
            && let (Some(before), Some(orientation)) = (before, orientation)
            && before != orientation
        {
            self.offer_rotation(orientation);
        }
    }

    pub(crate) fn built_in_output(&self) -> Option<Output> {
        self.shell
            .outputs
            .iter()
            .find(|output| meridian_displays::is_built_in(&output.name()))
            .cloned()
    }

    pub(crate) fn turning_output(&self) -> Option<Output> {
        let names: Vec<String> = self.shell.outputs.iter().map(Output::name).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let turning = meridian_displays::turning(&names)?;
        self.shell
            .outputs
            .iter()
            .find(|output| output.name() == turning)
            .cloned()
    }

    /// Claims the accelerometer while it could turn a display lit in the
    /// session in front, or offer the button that turns it once while the
    /// rotation is held and an app is in front, and lets go of it
    /// otherwise; tells whether the rotation is held.
    pub(crate) fn reconsider_accelerometer(&mut self) -> bool {
        let held = self.shell.desktop.behaviour.rotation_locked;
        let turning = self.turning_output();
        let lit = turning.as_ref().is_some_and(|output| self.lit(output));
        let offered = turning
            .as_ref()
            .is_some_and(|output| self.app_in_front(output));
        self.claim_accelerometer((!held || offered) && lit && self.in_front());
        held
    }

    fn claim_accelerometer(&mut self, wanted: bool) {
        let Some(asked) = &self.touch.sensors.asked else {
            return;
        };
        if std::mem::replace(&mut self.touch.sensors.rotation.claimed, wanted) != wanted {
            let _ = asked.try_send(Asked::AccelerometerWanted(wanted));
        }
    }

    pub(crate) fn reconsider_rotation(&mut self) {
        let held = self.reconsider_accelerometer();
        if !held {
            self.shell.rotate_button.withdraw();
        }
        let (false, Some(orientation)) = (held, self.touch.sensors.rotation.orientation) else {
            return;
        };
        let Some(output) = self.turning_output() else {
            return;
        };
        self.turn_display(&output, orientation.transform());
    }

    fn turn_display(&mut self, output: &Output, transform: Transform) {
        self.apply_display_transform(output, transform, true);
    }

    fn apply_display_transform(&mut self, output: &Output, transform: Transform, fade: bool) {
        if output.current_transform() == transform {
            return;
        }
        if fade {
            self.hold_pictures();
        }
        let change = Change {
            transform: Some(transform),
            ..Change::default()
        };
        if let Err(error) =
            self.configure_outputs(vec![(output.clone(), Setting::Enabled(change))], false)
        {
            warn!("{} not turned: {error}", output.name());
            return;
        }
        info!("{} turned to {transform:?}", output.name());
    }

    pub(crate) fn follow_held_rotation(&mut self) {
        if self.shell.desktop.behaviour.rotation_locked {
            self.reconsider_rotation();
        }
    }
}

#[cfg(test)]
mod tests;
