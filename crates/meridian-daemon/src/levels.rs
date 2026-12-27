//! How loud the default output plays and the default input hears, for
//! Settings' level meters: two streams taking what each carries, mixed into
//! one channel, adding up how loud it was since they were asked last.
//! The output's is passive, so it keeps no output awake.

use std::{cell::Cell, rc::Rc};

use pipewire::{
    keys,
    properties::PropertiesBox,
    spa::{pod::Pod, sys as spa_sys, utils::Direction},
    stream::{StreamFlags, StreamListener, StreamRc},
};

use crate::mixer::Core;

/// The name the meters' nodes go by.
pub const NODE_NAME: &str = "meridian-level";
const RATE: u32 = 48_000;
const FLOOR_DB: f64 = -60.0;

type Heard = Rc<Cell<(f64, u32)>>;

struct Meter {
    heard: Heard,
    _stream: StreamRc,
    _listener: StreamListener<Heard>,
}

pub struct Meters {
    output: Meter,
    input: Meter,
}

impl Meters {
    pub fn new(core: &Core) -> Result<Self, pipewire::Error> {
        Ok(Self {
            output: meter(core, true)?,
            input: meter(core, false)?,
        })
    }

    /// How loud the output and the input were since this was asked last,
    /// from 0 for silence to 1 for full scale, even in decibels as ears
    /// hear it.
    pub fn take(&self) -> (f64, f64) {
        let level = |meter: &Meter| level(meter.heard.replace((0.0, 0)));
        (level(&self.output), level(&self.input))
    }
}

fn level((squares, samples): (f64, u32)) -> f64 {
    if samples == 0 || !squares.is_finite() || squares <= 0.0 {
        return 0.0;
    }
    let decibels = 10.0 * (squares / f64::from(samples)).log10();
    if !decibels.is_finite() {
        return 0.0;
    }
    (1.0 - decibels / FLOOR_DB).clamp(0.0, 1.0)
}

fn accumulate_chunk(heard: (f64, u32), bytes: &[u8], offset: u32, size: u32) -> (f64, u32) {
    meridian_pipewire::f32_samples(bytes, offset, size).fold(heard, |(squares, samples), sample| {
        let sample = f64::from(sample);
        if !sample.is_finite() {
            return (squares, samples);
        }
        (squares + sample * sample, samples.saturating_add(1))
    })
}

fn meter_properties(output: bool) -> PropertiesBox {
    let mut properties =
        meridian_pipewire::capture_properties(NODE_NAME, "Level", "1024/48000", output);
    // Marking the meter as a monitor stream keeps WirePlumber from switching
    // Bluetooth headsets from A2DP to HFP when Settings opens the Sound page.
    properties.insert(*keys::STREAM_MONITOR, "true");
    if output {
        properties.insert(*keys::NODE_PASSIVE, "true");
    }
    properties
}

fn meter(core: &Core, output: bool) -> Result<Meter, pipewire::Error> {
    let stream = core.stream(NODE_NAME, meter_properties(output))?;
    let heard: Heard = Rc::new(Cell::new((0.0, 0)));
    let listener = stream
        .add_local_listener_with_user_data(Rc::clone(&heard))
        .process(|stream, heard| {
            let Some(mut buffer) = stream.dequeue_buffer() else {
                return;
            };
            let Some(data) = buffer.datas_mut().first_mut() else {
                return;
            };
            let offset = data.chunk().offset();
            let size = data.chunk().size();
            let Some(bytes) = data.data() else {
                return;
            };
            heard.set(accumulate_chunk(heard.get(), bytes, offset, size));
        })
        .register()?;
    let format = meridian_pipewire::f32_format(RATE, &[spa_sys::SPA_AUDIO_CHANNEL_MONO]);
    let format = Pod::from_bytes(&format).ok_or(pipewire::Error::CreationFailed)?;
    stream.connect(
        Direction::Input,
        None,
        StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS,
        &mut [format],
    )?;
    Ok(Meter {
        heard,
        _stream: stream,
        _listener: listener,
    })
}

#[cfg(test)]
mod tests;
