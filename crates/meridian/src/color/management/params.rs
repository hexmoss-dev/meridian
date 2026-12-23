use std::sync::{Mutex, atomic::Ordering};

use wayland_protocols::wp::color_management::v1::server::{
    wp_color_manager_v1,
    wp_image_description_creator_params_v1::{self, WpImageDescriptionCreatorParamsV1},
    wp_image_description_v1::{self, WpImageDescriptionV1},
};
use wayland_server::{Client, DataInit, DisplayHandle, New, Resource, WEnum};

use super::{
    ColorDescription, NEXT_IDENTITY, ProtocolTransfer, Record, fail_description, named_primaries,
    ready, transfer_functions,
};
use crate::{
    color::{Luminances, NamedPrimaries, Primaries, TransferFunction},
    dispatch::Requests,
    state::State,
};

#[derive(Debug, Default, Clone, Copy)]
pub(super) struct Params {
    pub(super) transfer: Option<ProtocolTransfer>,
    pub(super) primaries: Option<(Primaries, Option<NamedPrimaries>)>,
    pub(super) luminances: Option<Luminances>,
    pub(super) mastering_primaries: Option<Primaries>,
    pub(super) mastering_luminance: Option<(f64, f64)>,
    pub(super) max_cll: Option<u32>,
    pub(super) max_fall: Option<u32>,
}

impl Params {
    fn set_tf_named(
        &mut self,
        resource: &WpImageDescriptionCreatorParamsV1,
        tf: WEnum<wp_color_manager_v1::TransferFunction>,
    ) {
        if already_set(resource, self.transfer.is_some()) {
            return;
        }
        let found = transfer_functions(resource.version())
            .into_iter()
            .find(|&(named, _)| tf == WEnum::Value(named));
        match found {
            Some((_, transfer)) => self.transfer = Some(transfer),
            None => resource.post_error(
                wp_image_description_creator_params_v1::Error::InvalidTf,
                "that transfer function is not supported",
            ),
        }
    }

    fn set_tf_power(&mut self, resource: &WpImageDescriptionCreatorParamsV1, eexp: u32) {
        if already_set(resource, self.transfer.is_some()) {
            return;
        }
        if (10_000..=100_000).contains(&eexp) {
            self.transfer = Some(ProtocolTransfer::Standard(TransferFunction::Power(
                f64::from(eexp) / 10_000.0,
            )));
        } else {
            resource.post_error(
                wp_image_description_creator_params_v1::Error::InvalidTf,
                "the exponent is outside 1 to 10",
            );
        }
    }

    fn set_primaries_named(
        &mut self,
        resource: &WpImageDescriptionCreatorParamsV1,
        primaries: WEnum<wp_color_manager_v1::Primaries>,
    ) {
        if already_set(resource, self.primaries.is_some()) {
            return;
        }
        let found = NamedPrimaries::ALL
            .into_iter()
            .find(|&named| primaries == WEnum::Value(named_primaries(named)));
        match found {
            Some(named) => self.primaries = Some((named.primaries(), Some(named))),
            None => resource.post_error(
                wp_image_description_creator_params_v1::Error::InvalidPrimariesNamed,
                "those primaries are not supported",
            ),
        }
    }

    fn set_primaries(
        &mut self,
        resource: &WpImageDescriptionCreatorParamsV1,
        red: (i32, i32),
        green: (i32, i32),
        blue: (i32, i32),
        white: (i32, i32),
    ) {
        if already_set(resource, self.primaries.is_some()) {
            return;
        }
        self.primaries = Some((primaries_from_xy(red, green, blue, white), None));
    }

    fn set_mastering_display_primaries(
        &mut self,
        resource: &WpImageDescriptionCreatorParamsV1,
        red: (i32, i32),
        green: (i32, i32),
        blue: (i32, i32),
        white: (i32, i32),
    ) {
        if already_set(resource, self.mastering_primaries.is_some()) {
            return;
        }
        self.mastering_primaries = Some(primaries_from_xy(red, green, blue, white));
    }

    fn set_luminances(
        &mut self,
        resource: &WpImageDescriptionCreatorParamsV1,
        min_lum: u32,
        max_lum: u32,
        reference_lum: u32,
    ) {
        if already_set(resource, self.luminances.is_some()) {
            return;
        }
        let min = f64::from(min_lum) / 10_000.0;
        let (max, reference) = (f64::from(max_lum), f64::from(reference_lum));
        if max <= min || reference <= min {
            resource.post_error(
                wp_image_description_creator_params_v1::Error::InvalidLuminance,
                "the luminances are out of order",
            );
            return;
        }
        self.luminances = Some(Luminances::new(min, max, reference));
    }

    fn set_mastering_luminance(
        &mut self,
        resource: &WpImageDescriptionCreatorParamsV1,
        min_lum: u32,
        max_lum: u32,
    ) {
        if already_set(resource, self.mastering_luminance.is_some()) {
            return;
        }
        let (min, max) = (f64::from(min_lum) / 10_000.0, f64::from(max_lum));
        if max <= min {
            resource.post_error(
                wp_image_description_creator_params_v1::Error::InvalidLuminance,
                "the luminances are out of order",
            );
            return;
        }
        self.mastering_luminance = Some((min, max));
    }

    pub(super) fn build_description(&self) -> Result<ColorDescription, &'static str> {
        let (Some(transfer), Some((primaries, named))) = (self.transfer, self.primaries) else {
            return Err("a transfer function and primaries are needed");
        };
        if !primaries.is_valid() {
            return Err("the primaries do not form a valid color space");
        }
        if self
            .mastering_primaries
            .is_some_and(|mastering| !valid_mastering_primaries(&mastering))
        {
            return Err("the mastering display primaries do not form a valid color space");
        }
        let mut luminances = self
            .luminances
            .unwrap_or_else(|| transfer.default_luminances());
        // PQ is absolute: its range is ten thousand above its minimum.
        if transfer == ProtocolTransfer::Standard(TransferFunction::St2084Pq) {
            luminances.max = luminances.min + 10_000.0;
        }
        Ok(ColorDescription {
            transfer,
            primaries,
            named,
            luminances,
            target_primaries: self.mastering_primaries,
            target_luminance: self.mastering_luminance,
            max_cll: self.max_cll.filter(|&cll| cll > 0),
            max_fall: self.max_fall.filter(|&fall| fall > 0),
        })
    }

    fn create(
        &self,
        resource: &WpImageDescriptionCreatorParamsV1,
        image_description: New<WpImageDescriptionV1>,
        data_init: &mut DataInit<'_, State>,
    ) {
        use wp_image_description_creator_params_v1::Error;
        if self.transfer.is_none() || self.primaries.is_none() {
            resource.post_error(
                Error::IncompleteSet,
                "a transfer function and primaries are needed",
            );
            return;
        }
        if !light_levels_fit(self, resource.version()) {
            resource.post_error(Error::InvalidLuminance, "the light levels are out of order");
            return;
        }
        let built = match self.build_description() {
            Ok(built) => built,
            Err(reason) => {
                fail_description(
                    image_description,
                    data_init,
                    wp_image_description_v1::Cause::Unsupported,
                    reason,
                );
                return;
            }
        };
        let description = data_init.init(
            image_description,
            Record {
                description: Some(built),
                informative: false,
            },
        );
        ready(&description, NEXT_IDENTITY.fetch_add(1, Ordering::Relaxed));
    }
}

fn already_set(resource: &WpImageDescriptionCreatorParamsV1, set: bool) -> bool {
    if set {
        resource.post_error(
            wp_image_description_creator_params_v1::Error::AlreadySet,
            "that is set already",
        );
    }
    set
}

fn chromaticity(x: i32, y: i32) -> (f64, f64) {
    (f64::from(x) / 1_000_000.0, f64::from(y) / 1_000_000.0)
}

fn primaries_from_xy(
    red: (i32, i32),
    green: (i32, i32),
    blue: (i32, i32),
    white: (i32, i32),
) -> Primaries {
    Primaries {
        red: chromaticity(red.0, red.1),
        green: chromaticity(green.0, green.1),
        blue: chromaticity(blue.0, blue.1),
        white: chromaticity(white.0, white.1),
    }
}

pub(super) fn valid_mastering_primaries(primaries: &Primaries) -> bool {
    let in_cie_domain = |(x, y): (f64, f64)| {
        (0.0..=1.0).contains(&x) && y > 1e-6 && y <= 1.0 && x + y <= 1.0 + 1e-6
    };
    let points = [
        primaries.red,
        primaries.green,
        primaries.blue,
        primaries.white,
    ];
    points.into_iter().all(in_cie_domain) && primaries.is_valid()
}

#[derive(Debug)]
pub(super) struct Creator(Mutex<Params>);

impl Creator {
    pub(super) fn new() -> Self {
        Self(Mutex::new(Params::default()))
    }
}

impl Requests<WpImageDescriptionCreatorParamsV1> for Creator {
    fn request(
        &self,
        _state: &mut State,
        _client: &Client,
        resource: &WpImageDescriptionCreatorParamsV1,
        request: wp_image_description_creator_params_v1::Request,
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        use wp_image_description_creator_params_v1::Request;
        let mut params = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match request {
            Request::SetTfNamed { tf } => params.set_tf_named(resource, tf),
            Request::SetTfPower { eexp } => params.set_tf_power(resource, eexp),
            Request::SetPrimariesNamed { primaries } => {
                params.set_primaries_named(resource, primaries);
            }
            Request::SetPrimaries {
                r_x,
                r_y,
                g_x,
                g_y,
                b_x,
                b_y,
                w_x,
                w_y,
            } => params.set_primaries(resource, (r_x, r_y), (g_x, g_y), (b_x, b_y), (w_x, w_y)),
            Request::SetLuminances {
                min_lum,
                max_lum,
                reference_lum,
            } => params.set_luminances(resource, min_lum, max_lum, reference_lum),
            Request::SetMasteringDisplayPrimaries {
                r_x,
                r_y,
                g_x,
                g_y,
                b_x,
                b_y,
                w_x,
                w_y,
            } => params.set_mastering_display_primaries(
                resource,
                (r_x, r_y),
                (g_x, g_y),
                (b_x, b_y),
                (w_x, w_y),
            ),
            Request::SetMasteringLuminance { min_lum, max_lum } => {
                params.set_mastering_luminance(resource, min_lum, max_lum);
            }
            Request::SetMaxCll { max_cll } => {
                if !already_set(resource, params.max_cll.is_some()) {
                    params.max_cll = Some(max_cll);
                }
            }
            Request::SetMaxFall { max_fall } => {
                if !already_set(resource, params.max_fall.is_some()) {
                    params.max_fall = Some(max_fall);
                }
            }
            Request::Create { image_description } => {
                params.create(resource, image_description, data_init);
            }
            _ => {}
        }
    }
}

pub(super) fn light_levels_fit(params: &Params, version: u32) -> bool {
    let max_cll = params.max_cll.filter(|&level| level > 0);
    let max_fall = params.max_fall.filter(|&level| level > 0);
    if let (Some(cll), Some(fall)) = (max_cll, max_fall)
        && fall > cll
    {
        return false;
    }
    if version >= 2 {
        return true;
    }
    let Some((min, max)) = params.mastering_luminance else {
        return true;
    };
    [max_cll, max_fall]
        .into_iter()
        .flatten()
        .all(|level| f64::from(level) > min && f64::from(level) <= max)
}
