use std::collections::VecDeque;

use meridian_pipewire::{Profile, property, with_pod};
use pipewire::{
    device::{Device, DeviceListener},
    spa::{
        param::{ParamInfoFlags, ParamType},
        pod::{Object, Value, ValueArray},
        sys as spa,
        utils::result::AsyncSeq,
    },
};

use super::{Profiles, call::is_bluez_headset_profile_name};

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Volume {
    pub(super) muted: bool,
    pub(super) channels: Vec<f32>,
    pub(super) positions: Vec<u32>,
}

impl Volume {
    pub(super) fn from_props(object: &Object) -> Option<Self> {
        let mut muted = None;
        let mut channels = None;
        let mut scalar = None;
        let mut positions = Vec::new();
        for property in &object.properties {
            match (property.key, &property.value) {
                (spa::SPA_PROP_mute, Value::Bool(value)) => muted = Some(*value),
                (spa::SPA_PROP_channelVolumes, Value::ValueArray(ValueArray::Float(values)))
                    if !values.is_empty() =>
                {
                    channels = Some(values.clone());
                }
                (spa::SPA_PROP_volume, Value::Float(value)) => scalar = Some(*value),
                (spa::SPA_PROP_channelMap, Value::ValueArray(ValueArray::Id(ids))) => {
                    positions = ids.iter().map(|id| id.0).collect();
                }
                _ => {}
            }
        }
        let channels = channels.or_else(|| scalar.map(|value| vec![value]))?;
        Some(Self {
            muted: muted?,
            channels,
            positions,
        })
    }

    fn levels(&self) -> impl Iterator<Item = f64> + '_ {
        self.channels
            .iter()
            .map(|&linear| f64::from(linear.max(0.0)).cbrt())
    }

    pub(super) fn level(&self) -> f64 {
        self.levels().fold(0.0, f64::max)
    }

    fn side_level(&self, side: Side) -> Option<f64> {
        self.levels()
            .zip(&self.positions)
            .filter(|&(_, &position)| Side::of(position) == Some(side))
            .map(|(level, _)| level)
            .reduce(f64::max)
    }

    pub(super) fn balance(&self) -> Option<f64> {
        let left = self.side_level(Side::Left)?;
        let right = self.side_level(Side::Right)?;
        Some(if left.max(right) <= 0.0 {
            0.0
        } else if left >= right {
            right / left - 1.0
        } else {
            1.0 - left / right
        })
    }

    pub(super) fn at_level(&self, level: f64) -> Vec<f32> {
        let loudest = self.level();
        self.levels()
            .map(|channel| {
                let scaled = if loudest > 0.0 {
                    channel / loudest * level
                } else {
                    level
                };
                scaled.max(0.0).powi(3) as f32
            })
            .collect()
    }

    pub(super) fn balanced(&self, balance: f64) -> Vec<f32> {
        let balance = balance.clamp(-1.0, 1.0);
        let loudest = self.level();
        let wanted = |side| match side {
            Side::Left => loudest * (1.0 - balance.max(0.0)),
            Side::Right => loudest * (1.0 + balance.min(0.0)),
        };
        let mut levels: Vec<f64> = self.levels().collect();
        for side in [Side::Left, Side::Right] {
            let had = self.side_level(side).unwrap_or_default();
            for (level, &position) in levels.iter_mut().zip(&self.positions) {
                if Side::of(position) == Some(side) {
                    *level = if had > 0.0 {
                        *level / had * wanted(side)
                    } else {
                        wanted(side)
                    };
                }
            }
        }
        levels
            .into_iter()
            .map(|level| level.max(0.0).powi(3) as f32)
            .collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Left,
    Right,
}

impl Side {
    fn of(position: u32) -> Option<Self> {
        match position {
            spa::SPA_AUDIO_CHANNEL_FL
            | spa::SPA_AUDIO_CHANNEL_RL
            | spa::SPA_AUDIO_CHANNEL_SL
            | spa::SPA_AUDIO_CHANNEL_FLC
            | spa::SPA_AUDIO_CHANNEL_RLC
            | spa::SPA_AUDIO_CHANNEL_FLW
            | spa::SPA_AUDIO_CHANNEL_TFL
            | spa::SPA_AUDIO_CHANNEL_TRL => Some(Self::Left),
            spa::SPA_AUDIO_CHANNEL_FR
            | spa::SPA_AUDIO_CHANNEL_RR
            | spa::SPA_AUDIO_CHANNEL_SR
            | spa::SPA_AUDIO_CHANNEL_FRC
            | spa::SPA_AUDIO_CHANNEL_RRC
            | spa::SPA_AUDIO_CHANNEL_FRW
            | spa::SPA_AUDIO_CHANNEL_TFR
            | spa::SPA_AUDIO_CHANNEL_TRR => Some(Self::Right),
            _ => None,
        }
    }
}

#[derive(Debug, PartialEq)]
pub(super) struct Route {
    pub(super) index: i32,
    pub(super) device: i32,
    pub(super) direction: Option<u32>,
    pub(super) volume: Volume,
}

impl Route {
    pub(super) fn from_param(object: &Object) -> Option<Self> {
        let mut index = None;
        let mut device = None;
        let mut direction = None;
        let mut volume = None;
        for property in &object.properties {
            match (property.key, &property.value) {
                (spa::SPA_PARAM_ROUTE_index, Value::Int(value)) => index = Some(*value),
                (spa::SPA_PARAM_ROUTE_device, Value::Int(value)) => device = Some(*value),
                (spa::SPA_PARAM_ROUTE_direction, Value::Id(value)) => direction = Some(value.0),
                (spa::SPA_PARAM_ROUTE_props, Value::Object(props)) => {
                    volume = Volume::from_props(props);
                }
                _ => {}
            }
        }
        Some(Self {
            index: index?,
            device: device?,
            direction,
            volume: volume?,
        })
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct DeviceParamUpdates {
    pub(super) route: bool,
    pub(super) enum_profile: bool,
    pub(super) profile: bool,
    pub(super) cleared: bool,
}

#[derive(Default)]
pub(super) struct DeviceParams {
    pub(super) routes: Vec<Route>,
    pub(super) pending_routes: Vec<Route>,
    route_syncs: VecDeque<AsyncSeq>,
    pub(super) profiles: Vec<Profile>,
    pending_profiles: Vec<Profile>,
    profile_syncs: VecDeque<AsyncSeq>,
    pub(super) profile: Option<i32>,
    route_flags: Option<ParamInfoFlags>,
    enum_profile_flags: Option<ParamInfoFlags>,
    profile_flags: Option<ParamInfoFlags>,
}

impl DeviceParams {
    // PipeWire toggles SPA_PARAM_INFO_SERIAL or changes access flags only for
    // parameters that changed, so unchanged profile lists do not re-enumerate
    // on volume-only Route updates.
    pub(super) fn take_changed_params(
        &mut self,
        params: impl IntoIterator<Item = (ParamType, ParamInfoFlags)>,
    ) -> DeviceParamUpdates {
        let mut route = None;
        let mut enum_profile = None;
        let mut profile = None;
        for (kind, flags) in params {
            match kind {
                ParamType::Route => route = Some(flags),
                ParamType::EnumProfile => enum_profile = Some(flags),
                ParamType::Profile => profile = Some(flags),
                _ => {}
            }
        }
        let mut cleared = false;

        let route_changed = route != self.route_flags;
        self.route_flags = route;
        let route_readable = route.is_some_and(|flags| flags.contains(ParamInfoFlags::READ));
        if route_changed && !route_readable {
            cleared |= !self.routes.is_empty();
            self.routes.clear();
            self.pending_routes.clear();
            self.route_syncs.clear();
        }

        let enum_changed = enum_profile != self.enum_profile_flags;
        self.enum_profile_flags = enum_profile;
        let enum_readable = enum_profile.is_some_and(|flags| flags.contains(ParamInfoFlags::READ));
        if enum_changed && !enum_readable {
            cleared |= !self.profiles.is_empty();
            self.profiles.clear();
            self.pending_profiles.clear();
            self.profile_syncs.clear();
        }

        let profile_changed = profile != self.profile_flags;
        self.profile_flags = profile;
        let profile_readable = profile.is_some_and(|flags| flags.contains(ParamInfoFlags::READ));
        if profile_changed && !profile_readable {
            cleared |= self.profile.take().is_some();
        }

        DeviceParamUpdates {
            route: route_changed && route_readable,
            enum_profile: enum_changed && enum_readable,
            profile: profile_changed && profile_readable,
            cleared,
        }
    }

    // PipeWire discards the caller's enum_params seq and replies with its wire
    // async seq, so batch boundaries follow FIFO core.sync barriers instead.
    pub(super) fn queue_enum(&mut self, kind: ParamType, sync: AsyncSeq) {
        match kind {
            ParamType::Route => self.route_syncs.push_back(sync),
            ParamType::EnumProfile => self.profile_syncs.push_back(sync),
            _ => {}
        }
    }

    pub(super) fn apply_route(&mut self, route: Route) {
        if self.route_syncs.is_empty() {
            return;
        }
        self.pending_routes
            .retain(|kept| !(kept.device == route.device && kept.direction == route.direction));
        self.pending_routes.push(route);
    }

    pub(super) fn apply_profile_choice(&mut self, profile: Profile) {
        if self.profile_syncs.is_empty() {
            return;
        }
        self.pending_profiles
            .retain(|kept| kept.index != profile.index);
        self.pending_profiles.push(profile);
    }

    pub(super) fn finish_enum(&mut self, kind: ParamType, sync: AsyncSeq) -> bool {
        match kind {
            ParamType::Route if self.route_syncs.front() == Some(&sync) => {
                self.route_syncs.pop_front();
                let next = std::mem::take(&mut self.pending_routes);
                let changed = self.routes != next;
                self.routes = next;
                changed
            }
            ParamType::EnumProfile if self.profile_syncs.front() == Some(&sync) => {
                self.profile_syncs.pop_front();
                let next = std::mem::take(&mut self.pending_profiles);
                let changed = self.profiles != next;
                self.profiles = next;
                changed
            }
            _ => false,
        }
    }
}

pub(super) struct DeviceEntry {
    pub(super) proxy: Device,
    pub(super) _listener: DeviceListener,
    pub(super) device_api: Option<String>,
    pub(super) params: DeviceParams,
}

impl DeviceEntry {
    pub(super) fn profiles(&self) -> Profiles {
        offered(&self.params.profiles, self.params.profile)
    }

    fn active_profile_name(&self) -> Option<&str> {
        let current = self.params.profile?;
        self.params
            .profiles
            .iter()
            .find(|profile| profile.index == current)
            .map(|profile| profile.name.as_str())
    }

    pub(super) fn is_bluez_headset_profile(&self) -> bool {
        is_bluez_headset_profile_name(self.device_api.as_deref(), self.active_profile_name())
    }
}

pub(super) fn offered(profiles: &[Profile], current: Option<i32>) -> Profiles {
    let mut choices: Vec<&Profile> = profiles
        .iter()
        .filter(|profile| {
            current == Some(profile.index) || (profile.available && profile.name != "off")
        })
        .collect();
    choices.sort_by_key(|profile| (std::cmp::Reverse(profile.priority), profile.index));
    Profiles {
        choices: choices
            .into_iter()
            .map(|profile| (profile.index, profile.description.clone()))
            .collect(),
        current,
    }
}

pub(super) fn resolve_volume_mute(
    level: Option<f64>,
    explicit_muted: Option<bool>,
    current_muted: bool,
) -> bool {
    match explicit_muted {
        Some(muted) => muted,
        None => current_muted && level.is_none_or(|value| value <= 0.0),
    }
}

pub(super) fn channels_differ(current: &[f32], next: &[f32]) -> bool {
    current.len() != next.len()
        || current
            .iter()
            .zip(next)
            .any(|(before, after)| (before - after).abs() > 1e-6)
}

pub(super) fn send_route_props(device: &Device, route: &Route, props: Object, save: bool) {
    let route = Object {
        type_: spa::SPA_TYPE_OBJECT_ParamRoute,
        id: spa::SPA_PARAM_Route,
        properties: vec![
            property(spa::SPA_PARAM_ROUTE_index, Value::Int(route.index)),
            property(spa::SPA_PARAM_ROUTE_device, Value::Int(route.device)),
            property(spa::SPA_PARAM_ROUTE_props, Value::Object(props)),
            property(spa::SPA_PARAM_ROUTE_save, Value::Bool(save)),
        ],
    };
    with_pod(route, |pod| device.set_param(ParamType::Route, 0, pod));
}
