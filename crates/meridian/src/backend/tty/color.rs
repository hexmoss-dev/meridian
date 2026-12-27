use anyhow::anyhow;
use meridian_kms as kms;

use super::super::signal;
use super::{
    EIGHT_BIT_FORMATS, TEN_BIT_FORMATS, Tty, fourccs_for,
    screen::{Screen, ScreenHdr, Signal},
};
use crate::{
    color::Primaries,
    night_light,
    outputs::{Mode, Output, gamma::Ramps},
    render::target::Target,
};

impl Tty {
    /// Shows every display at a warmth, through its LUT, but those an app
    /// set the ramps of.
    pub fn set_warmth(&mut self, kelvin: f64) {
        self.warmth = kelvin;
        for screen in &mut self.screens {
            shade(screen, kelvin);
        }
        self.wake();
    }

    pub fn gamma_size(&self, output: &Output) -> Option<usize> {
        let screen = self.screen(output)?;
        let size = screen.crtc.gamma_length;
        (size > 0 && screen.crtc.props.get("GAMMA_LUT").is_some()).then_some(size as usize)
    }

    /// Shows a display through an app's gamma ramps, or with none at the
    /// night light's warmth again. Refused in HDR, whose LUT makes the
    /// signal.
    pub fn set_gamma(&mut self, output: &Output, ramps: Option<Ramps>) -> bool {
        let warmth = self.warmth;
        let Some(screen) = self.screen_mut(output) else {
            return false;
        };
        if ramps.is_some() && screen.hdr_on() {
            return false;
        }
        screen.gamma = ramps;
        let shaded = shade(screen, warmth);
        self.wake();
        shaded
    }

    /// Checks whether `output` can switch to `mode` without mutating state.
    pub fn check_mode(&self, output: &Output, mode: Mode) -> anyhow::Result<()> {
        if self
            .virtuals
            .iter()
            .any(|display| display.output() == output)
        {
            return Ok(());
        }
        let screen = self
            .screen(output)
            .ok_or_else(|| anyhow!("{} is gone", output.name()))?;
        listed_mode(&screen.modes, &output.name(), mode)?;
        Ok(())
    }

    /// Shows a mode the display lists, in buffers of its size.
    pub fn set_mode(&mut self, output: &Output, mode: Mode) -> anyhow::Result<()> {
        if let Some(display) = self
            .virtuals
            .iter_mut()
            .find(|display| display.output() == output)
        {
            return display.screen.resize(&mut self.gpu, mode.size);
        }
        let ask = self.session.is_active();
        let index = self
            .screens
            .iter()
            .position(|screen| screen.output == *output)
            .ok_or_else(|| anyhow!("{} is gone", output.name()))?;
        let screen = &mut self.screens[index];
        let listed = listed_mode(&screen.modes, &output.name(), mode)?;
        let before = screen.wanted.mode;
        screen.wanted.mode = Some(listed);
        let fourccs = fourccs_for(screen.ten_bit == Some(true));
        let result = screen.make_swapchain(&self.device, &mut self.gpu, fourccs, ask);
        super::screen::finish_mode_change(
            &mut screen.wanted,
            &mut screen.refresh_policy,
            before,
            listed,
            result.is_ok(),
        );
        result
    }

    /// Whether an output's connector and CRTC let its refresh rate follow
    /// what is drawn.
    pub fn has_variable_refresh_rate(&self, output: &Output) -> bool {
        self.screen(output).is_some_and(|screen| {
            screen.connector.vrr_capable() && screen.crtc.props.get("VRR_ENABLED").is_some()
        })
    }

    /// Whether an output currently wants or uses variable refresh rate.
    pub fn variable_refresh_rate(&self, output: &Output) -> Option<bool> {
        self.screen(output).map(|screen| screen.wanted.vrr)
    }

    /// Lets an output's refresh rate follow what is drawn from its next
    /// frame on, or not. False when it cannot.
    pub fn use_variable_refresh_rate(&mut self, output: &Output, on: bool) -> bool {
        if on && !self.has_variable_refresh_rate(output) {
            return false;
        }
        let Some(screen) = self.screen_mut(output) else {
            return false;
        };
        if screen.vrr_rejected == Some(on) {
            return false;
        }
        screen.wanted.vrr = on;
        true
    }

    /// Whether an output shows 10 bits a color channel; none where it
    /// cannot.
    pub fn ten_bit(&self, output: &Output) -> Option<bool> {
        self.screen(output)?.ten_bit
    }

    /// Shows 10 bits a color channel on an output, or 8, the link to its
    /// display held to 8 as well.
    pub fn set_ten_bit(&mut self, output: &Output, on: bool) -> anyhow::Result<()> {
        if !self.session.is_active() {
            return Err(anyhow!("the displays are with another session"));
        }
        let index = self
            .screens
            .iter()
            .position(|screen| screen.output == *output)
            .ok_or_else(|| anyhow!("{} is gone", output.name()))?;
        let screen = &mut self.screens[index];
        if screen.ten_bit.is_none() {
            return Err(anyhow!("{} cannot show 10 bits a channel", output.name()));
        }
        if !on && screen.hdr_on() {
            return Err(anyhow!("{} shows HDR, which needs 10 bits", output.name()));
        }
        let wanted: &[u32] = if on {
            &TEN_BIT_FORMATS[..2]
        } else {
            &EIGHT_BIT_FORMATS
        };
        let bpc_range = screen
            .connector
            .props
            .get("max bpc")
            .and_then(kms::Prop::range);
        let name = output.name();
        with_ten_bit_bpc(
            screen,
            |screen| &mut screen.wanted.max_bpc,
            bpc_range,
            on,
            |screen| {
                if !screen
                    .fourcc()
                    .is_some_and(|fourcc| wanted.contains(&fourcc))
                {
                    screen
                        .make_swapchain(&self.device, &mut self.gpu, wanted, true)
                        .map_err(|_| {
                            anyhow!(
                                "{name} cannot be shown in {} bits a channel",
                                if on { 10 } else { 8 }
                            )
                        })?;
                }
                Ok::<(), anyhow::Error>(())
            },
        )?;
        screen.ten_bit = Some(on);
        Ok(())
    }

    pub fn target(&self, output: &Output) -> Target {
        self.screen(output)
            .map_or(Target::SDR, |screen| screen.target)
    }

    /// Validated EDID chromaticity primaries and white point for `output`.
    pub fn primaries(&self, output: &Output) -> Option<Primaries> {
        self.screen(output)?.primaries
    }

    /// Whether an output shows HDR; none where it cannot.
    pub fn hdr(&self, output: &Output) -> Option<bool> {
        self.screen(output)?.hdr.as_ref().map(|hdr| hdr.on)
    }

    /// The peak an output in HDR is drawn up to, in cd/m², the one it is
    /// drawn up to without one set, and whether its EDID gives that; none
    /// where it cannot show HDR.
    pub fn hdr_peak(&self, output: &Output) -> Option<(f64, f64, bool)> {
        let hdr = self.screen(output)?.hdr.as_ref()?;
        Some((hdr.levels().1, hdr.info.peak, hdr.info.peak_said))
    }

    /// How much of its light an output in HDR shows, from 0 to 1; none
    /// where it cannot show HDR.
    pub fn picture_brightness(&self, output: &Output) -> Option<f64> {
        Some(self.screen(output)?.hdr.as_ref()?.picture)
    }

    /// Dims the picture of an output in HDR to `level` of its light.
    pub fn set_picture_brightness(&mut self, output: &Output, level: f64) -> anyhow::Result<()> {
        let warmth = self.warmth;
        let screen = self
            .screen_mut(output)
            .ok_or_else(|| anyhow!("{} is gone", output.name()))?;
        let Some(hdr) = &mut screen.hdr else {
            return Err(anyhow!("{} cannot show HDR", output.name()));
        };
        hdr.picture = level.clamp(0.0, 1.0);
        if screen.hdr_on() {
            shade(screen, warmth);
            self.wake();
        }
        Ok(())
    }

    /// Switches an output to HDR, 10 bits a channel and all, or back. A
    /// modeset.
    pub fn set_hdr(&mut self, output: &Output, on: bool) -> anyhow::Result<()> {
        if !self.session.is_active() {
            return Err(anyhow!("the displays are with another session"));
        }
        let index = self
            .screens
            .iter()
            .position(|screen| screen.output == *output)
            .ok_or_else(|| anyhow!("{} is gone", output.name()))?;
        if self.screens[index].hdr.is_none() {
            return Err(anyhow!("{} cannot show HDR", output.name()));
        }
        let was_ten_bit = self.screens[index].ten_bit == Some(true);
        if on {
            self.set_ten_bit(output, true)?;
        }
        let warmth = self.warmth;
        let device = &self.device;
        let outcome = switch_hdr_state(
            &output.name(),
            &mut self.screens[index],
            on,
            |target| (&mut target.hdr, &mut target.wanted),
            |target| {
                signal_hdr(target);
                shade(target, warmth)
            },
            |target| target.test_wanted(device),
        );
        if outcome.is_err() {
            if on
                && !was_ten_bit
                && let Err(error) = self.set_ten_bit(output, false)
            {
                tracing::warn!(
                    "{} could not restore 8 bits after HDR rejection: {error}",
                    output.name()
                );
            }
            return outcome;
        }
        self.screens[index].retarget(self.sdr_white);
        Ok(())
    }

    /// Where SDR white sits on the outputs in HDR, in cd/m², and the peak
    /// each is drawn up to in place of its EDID's, as `peak` has it.
    pub fn set_hdr_levels(&mut self, sdr_white: f64, peak: impl Fn(&Output) -> Option<f64>) {
        self.sdr_white = sdr_white;
        for screen in &mut self.screens {
            let wanted = peak(&screen.output);
            let Some(hdr) = &mut screen.hdr else {
                continue;
            };
            hdr.peak = wanted;
            screen.retarget(sdr_white);
            if screen.hdr_on() {
                signal_hdr(screen);
                shade(screen, self.warmth);
            }
        }
    }
}

/// Takes the signal as whoever had the display last left it, so that going
/// between the login screen and a session does not blank it: HDR stays HDR
/// where it is shown at 10 bits, else goes back to SDR. The display is
/// shaded at `warmth`.
pub(super) fn adopt(screen: &mut Screen, sdr_white: f64, warmth: f64) {
    let signalled = signal::signalled(&screen.connector);
    adopt_hdr_signal(
        signalled,
        screen.ten_bit,
        screen.hdr.as_mut(),
        &mut screen.wanted,
        |on| signal::colorspace(&screen.connector, on),
    );
    screen.retarget(sdr_white);
    shade(screen, warmth);
}

pub(super) struct ColorState<'a> {
    pub(super) ten_bit: Option<bool>,
    pub(super) hdr: &'a mut Option<ScreenHdr>,
    pub(super) target: &'a mut Target,
    pub(super) wanted: &'a mut Signal,
    pub(super) crtc: &'a kms::Crtc,
    pub(super) gamma: Option<&'a Ramps>,
}

/// Reapplies the screen's own HDR and warmth state after another session or
/// sleep touched the CRTC, preserving active HDR when the link still runs at
/// 10 bits and resetting SDR colorspace, metadata, target, and LUT otherwise.
pub(super) fn reapply(screen: &mut Screen, sdr_white: f64, warmth: f64) {
    let signalled = signal::signalled(&screen.connector);
    let target_changed = reapply_color_state(
        &mut ColorState {
            ten_bit: screen.ten_bit,
            hdr: &mut screen.hdr,
            target: &mut screen.target,
            wanted: &mut screen.wanted,
            crtc: &screen.crtc,
            gamma: screen.gamma.as_ref(),
        },
        signalled,
        sdr_white,
        warmth,
        |on| signal::colorspace(&screen.connector, on),
    );
    if target_changed {
        screen.forget_contents();
    }
}

pub(super) fn reapply_color_state(
    screen: &mut ColorState<'_>,
    signalled: bool,
    sdr_white: f64,
    warmth: f64,
    colorspace: impl FnOnce(bool) -> Option<u64>,
) -> bool {
    let hdr_on = if let Some(active) = screen.hdr.as_mut() {
        active.on &= screen.ten_bit == Some(true);
        active.on
    } else {
        false
    };
    if signalled || hdr_on || screen.wanted.colorspace.is_some() || screen.wanted.metadata.is_some()
    {
        set_hdr_signal(screen.hdr.as_ref(), screen.wanted, colorspace);
    }
    let target = super::screen::target_for(screen.hdr.as_ref(), sdr_white);
    let target_changed = target != *screen.target;
    *screen.target = target;
    shade_signal(
        screen.crtc,
        screen.hdr.as_ref(),
        screen.gamma,
        screen.wanted,
        warmth,
    );
    target_changed
}

fn adopt_hdr_signal(
    signalled: bool,
    ten_bit: Option<bool>,
    mut hdr: Option<&mut ScreenHdr>,
    wanted: &mut Signal,
    colorspace: impl FnOnce(bool) -> Option<u64>,
) {
    let shown = signalled && ten_bit == Some(true);
    let hdr_on = if let Some(active) = hdr.as_deref_mut() {
        active.on = shown;
        active.on
    } else {
        false
    };
    if signalled || hdr_on || wanted.colorspace.is_some() || wanted.metadata.is_some() {
        set_hdr_signal(hdr.as_deref(), wanted, colorspace);
    }
}

fn set_hdr_signal(
    hdr: Option<&ScreenHdr>,
    wanted: &mut Signal,
    colorspace: impl FnOnce(bool) -> Option<u64>,
) {
    let on = hdr.filter(|state| state.on);
    wanted.colorspace = colorspace(on.is_some());
    wanted.metadata = on.map(|state| signal::metadata(&state.info, state.peak));
}

fn switch_hdr_state<T>(
    output_name: &str,
    state: &mut T,
    on: bool,
    get_hdr_wanted: impl Fn(&mut T) -> (&mut Option<ScreenHdr>, &mut Signal),
    shade_and_signal: impl FnOnce(&mut T) -> bool,
    test_modeset: impl FnOnce(&T) -> bool,
) -> anyhow::Result<()> {
    let (prev_on, prev_wanted) = {
        let (hdr, wanted) = get_hdr_wanted(state);
        (hdr.as_ref().is_some_and(|active| active.on), wanted.clone())
    };
    if let Some(hdr) = get_hdr_wanted(state).0.as_mut() {
        hdr.on = on;
    }
    let shaded = shade_and_signal(state);
    if on && (!shaded || !test_modeset(state)) {
        let (hdr, wanted) = get_hdr_wanted(state);
        if let Some(active) = hdr.as_mut() {
            active.on = prev_on;
        }
        *wanted = prev_wanted;
        return Err(anyhow!("{output_name} rejected HDR modeset"));
    }
    Ok(())
}

fn signal_hdr(screen: &mut Screen) {
    set_hdr_signal(screen.hdr.as_ref(), &mut screen.wanted, |on| {
        signal::colorspace(&screen.connector, on)
    });
}

fn shade(screen: &mut Screen, kelvin: f64) -> bool {
    shade_signal(
        &screen.crtc,
        screen.hdr.as_ref(),
        screen.gamma.as_ref(),
        &mut screen.wanted,
        kelvin,
    )
}

fn shade_signal(
    crtc: &kms::Crtc,
    hdr: Option<&ScreenHdr>,
    gamma: Option<&Ramps>,
    wanted: &mut Signal,
    kelvin: f64,
) -> bool {
    if crtc.props.get("GAMMA_LUT").is_none() {
        return false;
    }
    if let Some(active) = hdr.filter(|state| state.on) {
        let gains = night_light::gains(kelvin).map(|gain| gain * active.picture);
        let lut = signal::pq_lut(crtc, active.levels(), gains);
        let shaded = lut.is_some();
        wanted.lut = lut;
        return shaded;
    }
    if let Some(ramps) = gamma {
        wanted.lut = Some(signal::ramps_lut(ramps));
        return true;
    }
    let size = crtc.gamma_length as usize;
    // At no warmth the picture goes through as it is.
    wanted.lut = (size > 0 && kelvin < f64::from(night_light::NEUTRAL))
        .then(|| signal::ramps_lut(&night_light::ramps(kelvin, size)));
    true
}

struct FallbackScreen<'a> {
    ten_bit: &'a mut Option<bool>,
    hdr: &'a mut Option<ScreenHdr>,
    target: &'a mut Target,
    wanted: &'a mut Signal,
    max_bpc_range: Option<(u64, u64)>,
    crtc: &'a kms::Crtc,
    gamma: Option<&'a Ramps>,
}

fn clear_ten_bit_and_hdr(
    screen: &mut FallbackScreen<'_>,
    warmth: f64,
    colorspace: impl FnOnce(bool) -> Option<u64>,
) -> bool {
    let was_ten_bit = screen.ten_bit.take().is_some();
    let prev_hdr = screen.hdr.take();
    let was_hdr_on = prev_hdr.as_ref().is_some_and(|hdr| hdr.on);
    let had_hdr = prev_hdr.is_some();
    let was_hdr_target = *screen.target != Target::SDR;
    *screen.target = Target::SDR;
    if was_hdr_on || screen.wanted.colorspace.is_some() || screen.wanted.metadata.is_some() {
        set_hdr_signal(None, screen.wanted, colorspace);
    }
    if screen.wanted.max_bpc.is_some() {
        screen.wanted.max_bpc = screen.max_bpc_range.map(|(low, high)| 8.clamp(low, high));
    }
    shade_signal(screen.crtc, None, screen.gamma, screen.wanted, warmth);
    was_ten_bit || had_hdr || was_hdr_target
}

/// Drops 10-bit and HDR state when a display falls back to 8-bit or software
/// rendering, returning whether reported capability or state changed.
pub(super) fn drop_ten_bit_and_hdr(screen: &mut Screen, warmth: f64) -> bool {
    let was_hdr_target = screen.target != Target::SDR;
    let max_bpc_range = screen
        .connector
        .props
        .get("max bpc")
        .and_then(kms::Prop::range);
    let changed = clear_ten_bit_and_hdr(
        &mut FallbackScreen {
            ten_bit: &mut screen.ten_bit,
            hdr: &mut screen.hdr,
            target: &mut screen.target,
            wanted: &mut screen.wanted,
            max_bpc_range,
            crtc: &screen.crtc,
            gamma: screen.gamma.as_ref(),
        },
        warmth,
        |on| signal::colorspace(&screen.connector, on),
    );
    if was_hdr_target {
        screen.forget_contents();
    }
    changed
}

/// Range to raise `max bpc` on initial 10-bit probe when the connector's
/// current link depth is below 10 and the link can carry 10+ bits.
pub(super) fn connect_ten_bit_bpc_range(props: &kms::Props) -> Option<(u64, u64)> {
    let prop = props.get("max bpc")?;
    let (low, high) = prop.range()?;
    (prop.value < 10 && high >= 10).then_some((low, high))
}

fn listed_mode(
    modes: &[kms::drm::control::Mode],
    output_name: &str,
    wanted: Mode,
) -> anyhow::Result<kms::drm::control::Mode> {
    modes
        .iter()
        .copied()
        .find(|&listed| Mode::from(listed) == wanted)
        .ok_or_else(|| anyhow!("{output_name} does not list that mode"))
}

pub(super) fn with_ten_bit_bpc<T, E>(
    state: &mut T,
    max_bpc: fn(&mut T) -> &mut Option<u64>,
    range: Option<(u64, u64)>,
    on: bool,
    apply: impl FnOnce(&mut T) -> Result<(), E>,
) -> Result<(), E> {
    let previous = *max_bpc(state);
    if let Some((low, high)) = range {
        *max_bpc(state) = Some(if on { high } else { 8.clamp(low, high) });
    }
    let outcome = apply(state);
    if outcome.is_err() {
        *max_bpc(state) = previous;
    }
    outcome
}

#[cfg(test)]
mod tests;
