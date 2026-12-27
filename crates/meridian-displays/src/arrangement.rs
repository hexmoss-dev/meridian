//! Displays as wlr-output-management tells of them, and how a new setup of
//! them is worked out: turned on, resized, mirrored, joined.

use crate::layouts::{Identity, Kept};

/// One of a display's modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mode {
    pub width: i32,
    pub height: i32,
    /// In mHz; 0 when the display did not say.
    pub refresh: i32,
    pub preferred: bool,
}

/// How bright a display in HDR is drawn at most, in cd/m².
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Peak {
    pub drawn: u32,
    /// What it is drawn up to without one set.
    pub default: u32,
    /// Whether its EDID provides the default (false when assumed).
    pub from_edid: bool,
}

/// A display.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Head {
    pub name: String,
    pub description: String,
    pub make: String,
    pub model: String,
    pub serial: String,
    pub modes: Vec<Mode>,
    /// None while the display is off.
    pub current: Option<Mode>,
    pub enabled: bool,
    pub x: i32,
    pub y: i32,
    /// A `wl_output` transform.
    pub transform: u32,
    pub scale: f64,
    pub variable_refresh_rate: bool,
    /// High dynamic range, where the compositor tells.
    pub hdr_capable: bool,
    pub hdr: bool,
    /// How bright it is drawn in HDR at most, where the compositor tells.
    pub hdr_peak: Option<Peak>,
    /// How much of its light it shows in HDR, from 0 to 1000, where the
    /// compositor tells.
    pub picture_brightness: Option<u32>,
    /// 10 bits a color channel, where the compositor tells.
    pub ten_bit_capable: bool,
    pub ten_bit: bool,
}

impl Head {
    pub fn identity(&self) -> Identity {
        Identity {
            connector: self.name.clone(),
            make: self.make.clone(),
            model: self.model.clone(),
            serial: self.serial.clone(),
        }
    }

    fn lists_sizes(&self) -> bool {
        !self.modes.is_empty()
    }

    fn has_size(&self, width: i32, height: i32) -> bool {
        !self.lists_sizes()
            || self
                .modes
                .iter()
                .any(|mode| mode.width == width && mode.height == height)
    }

    /// The refresh rates it has at a size, fastest first.
    pub fn refreshes_at(&self, width: i32, height: i32) -> Vec<i32> {
        let mut refreshes: Vec<i32> = Vec::new();
        for mode in &self.modes {
            if mode.width == width && mode.height == height && !refreshes.contains(&mode.refresh) {
                refreshes.push(mode.refresh);
            }
        }
        refreshes.sort_unstable_by(|a, b| b.cmp(a));
        refreshes
    }
}

/// How a display is to be set up.
#[derive(Debug, Clone, PartialEq)]
pub struct Setup {
    pub head: Head,
    pub enabled: bool,
    /// 0 by 0 leaves the display in the mode it was last in.
    pub width: i32,
    pub height: i32,
    pub refresh: i32,
    pub x: i32,
    pub y: i32,
    pub transform: u32,
    pub scale: f64,
    pub variable_refresh_rate: bool,
    pub hdr: bool,
    pub ten_bit: bool,
}

fn valid_scale(scale: f64) -> f64 {
    if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    }
}

impl Setup {
    /// The display as it is.
    pub fn of(head: &Head) -> Self {
        let mode = head.current;
        Self {
            head: head.clone(),
            enabled: head.enabled,
            width: mode.map_or(0, |mode| mode.width),
            height: mode.map_or(0, |mode| mode.height),
            refresh: mode.map_or(0, |mode| mode.refresh),
            x: head.x,
            y: head.y,
            transform: head.transform,
            scale: head.scale,
            variable_refresh_rate: head.variable_refresh_rate,
            hdr: head.hdr,
            ten_bit: head.ten_bit,
        }
    }

    /// The width it takes in the layout.
    pub fn logical_width(&self) -> i32 {
        let width = if self.transform.is_multiple_of(2) {
            self.width
        } else {
            self.height
        };
        (f64::from(width) / valid_scale(self.scale)).round() as i32
    }

    /// The height it takes in the layout.
    pub fn logical_height(&self) -> i32 {
        let height = if self.transform.is_multiple_of(2) {
            self.height
        } else {
            self.width
        };
        (f64::from(height) / valid_scale(self.scale)).round() as i32
    }

    /// The size it is set to, keeping the refresh rate where the display has
    /// it at that size, or else taking the one it prefers there, or else its
    /// fastest.
    pub fn set_size(&mut self, width: i32, height: i32) {
        let refreshes = self.head.refreshes_at(width, height);
        self.width = width;
        self.height = height;
        if refreshes.contains(&self.refresh) {
            return;
        }
        self.refresh = self
            .head
            .modes
            .iter()
            .find(|mode| mode.preferred && mode.width == width && mode.height == height)
            .map(|mode| mode.refresh)
            .or_else(|| refreshes.first().copied())
            .unwrap_or(0);
    }

    /// As it is kept, for the next time the same displays are plugged in.
    pub fn kept(&self, primary: bool) -> Kept {
        Kept {
            identity: self.head.identity(),
            enabled: self.enabled,
            width: self.width,
            height: self.height,
            refresh: self.refresh,
            x: self.x,
            y: self.y,
            transform: self.transform,
            scale: self.scale,
            primary,
            variable_refresh_rate: self.variable_refresh_rate,
            hdr: self.hdr,
        }
    }
}

/// Moves the displays right of and below one that changed size so they
/// still touch it.
pub fn keep_touching(setups: &mut [Setup], before: &Setup, after: &Setup) {
    if !before.enabled {
        return;
    }
    let right = before.x.saturating_add(before.logical_width());
    let bottom = before.y.saturating_add(before.logical_height());
    let (width, height) = if after.enabled {
        (after.logical_width(), after.logical_height())
    } else {
        (0, 0)
    };
    let width_change = width.saturating_sub(before.logical_width());
    let height_change = height.saturating_sub(before.logical_height());
    for other in setups
        .iter_mut()
        .filter(|other| other.head.name != before.head.name && other.enabled)
    {
        if other.x >= right {
            other.x = other.x.saturating_add(width_change);
        }
        if other.y >= bottom {
            other.y = other.y.saturating_add(height_change);
        }
    }
}

/// Turns the display at `index` on right of the others, in the mode it has,
/// or else the one it prefers, or else the first it lists.
pub fn turn_on(setups: &mut [Setup], index: usize) {
    let x = setups
        .iter()
        .enumerate()
        .filter(|&(other, setup)| other != index && setup.enabled)
        .map(|(_, setup)| setup.x.saturating_add(setup.logical_width()))
        .max()
        .unwrap_or(0)
        .max(0);
    let setup = &mut setups[index];
    setup.enabled = true;
    setup.x = x;
    setup.y = 0;
    if setup.width != 0 {
        return;
    }
    let modes = &setup.head.modes;
    if let Some(mode) = modes.iter().find(|mode| mode.preferred).or(modes.first()) {
        setup.width = mode.width;
        setup.height = mode.height;
        setup.refresh = mode.refresh;
    }
}

/// Whether the displays that are on, two or more, all show the same.
pub fn mirrored(setups: &[Setup]) -> bool {
    let mut enabled = setups.iter().filter(|setup| setup.enabled);
    let Some(first) = enabled.next() else {
        return false;
    };
    let mut count = 1;
    for setup in enabled {
        count += 1;
        if (
            setup.x,
            setup.y,
            setup.logical_width(),
            setup.logical_height(),
        ) != (
            first.x,
            first.y,
            first.logical_width(),
            first.logical_height(),
        ) {
            return false;
        }
    }
    count > 1
}

/// Has every display that is on show the same, at the largest size they
/// all have, and at the scale and orientation of the first. False when they
/// have no size in common.
pub fn mirror(setups: &mut [Setup]) -> bool {
    let enabled: Vec<&Setup> = setups.iter().filter(|setup| setup.enabled).collect();
    let [first, ..] = enabled[..] else {
        return false;
    };
    if enabled.len() < 2 {
        return false;
    }
    let sizes: Vec<(i32, i32)> = enabled
        .iter()
        .find(|setup| setup.head.lists_sizes())
        .map_or_else(
            || vec![(first.width, first.height)],
            |lister| {
                lister
                    .head
                    .modes
                    .iter()
                    .map(|mode| (mode.width, mode.height))
                    .collect()
            },
        );
    let mut best: Option<(i32, i32)> = None;
    for (width, height) in sizes {
        let common = enabled
            .iter()
            .all(|setup| setup.head.has_size(width, height));
        if common
            && best.is_none_or(|(w, h)| {
                i64::from(width) * i64::from(height) > i64::from(w) * i64::from(h)
            })
        {
            best = Some((width, height));
        }
    }
    let Some((width, height)) = best else {
        return false;
    };
    let (scale, transform) = (first.scale, first.transform);
    for setup in setups.iter_mut().filter(|setup| setup.enabled) {
        setup.set_size(width, height);
        setup.x = 0;
        setup.y = 0;
        setup.scale = scale;
        setup.transform = transform;
    }
    true
}

/// Puts the displays that are on side by side, left to right in the order
/// they are in.
pub fn join(setups: &mut [Setup]) {
    let mut enabled: Vec<&mut Setup> = setups.iter_mut().filter(|setup| setup.enabled).collect();
    enabled.sort_by_key(|setup| setup.x);
    let mut x = 0_i32;
    for setup in enabled {
        setup.x = x;
        setup.y = 0;
        x = x.saturating_add(setup.logical_width());
    }
}

#[cfg(test)]
mod tests;
