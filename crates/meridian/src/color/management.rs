//! `color-management-v1`: clients say what color space their surfaces are
//! in, from parameters, and learn what outputs show: sRGB, or for one in HDR
//! the PQ signal it takes, SDR white at reference and its peak as target.
//! Each surface is best drawn in the space of the output it shows on most.
//! Surfaces in another space than the output's are converted as they are
//! drawn.

mod params;

use std::{
    collections::VecDeque,
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use wayland_protocols::wp::color_management::v1::server::{
    wp_color_management_output_v1::{self, WpColorManagementOutputV1},
    wp_color_management_surface_feedback_v1::{self, WpColorManagementSurfaceFeedbackV1},
    wp_color_management_surface_v1::{self, WpColorManagementSurfaceV1},
    wp_color_manager_v1::{self, WpColorManagerV1},
    wp_image_description_info_v1::WpImageDescriptionInfoV1,
    wp_image_description_v1::{self, WpImageDescriptionV1},
};
use wayland_server::{
    Client, DataInit, DisplayHandle, New, Resource, WEnum, Weak, backend::ClientId,
    protocol::wl_surface::WlSurface,
};

use self::params::{Creator, valid_mastering_primaries};
#[cfg(test)]
use self::params::{Params, light_levels_fit};
use super::{
    Conversion, Description, HLG_DEFAULT_LUMINANCES, Luminances, NamedPrimaries, OUTPUT, Primaries,
    TransferFunction,
};
use crate::{
    compositor::{Cacheable, SurfaceData, with_states},
    dispatch::{Binds, Requests},
    extension::{attach, attached},
    outputs::{Output, WeakOutput},
    render::target::Target,
    state::State,
};

const VERSION: u32 = 2;

const OUTPUT_IDENTITY: u64 = 1;
/// How many outputs' descriptions keep their identities: a peak slid along
/// makes one at each step, and one forgotten only gets a new identity.
const TOLD_KEPT: usize = 16;
static NEXT_IDENTITY: AtomicU64 = AtomicU64::new(OUTPUT_IDENTITY + 1);

/// Transfer function supported by `wp-color-management-v1`, including HLG.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ProtocolTransfer {
    Standard(TransferFunction),
    Hlg,
}

impl ProtocolTransfer {
    fn default_luminances(self) -> Luminances {
        match self {
            Self::Standard(transfer) => transfer.default_luminances(),
            Self::Hlg => HLG_DEFAULT_LUMINANCES,
        }
    }
}

/// Full colorimetric image description carried by `wp-color-management-v1`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColorDescription {
    pub transfer: ProtocolTransfer,
    pub primaries: Primaries,
    /// The named primaries, when they were named.
    pub named: Option<NamedPrimaries>,
    pub luminances: Luminances,
    /// Target color volume primaries: mastering display primaries for client
    /// surfaces, or display EDID primaries for outputs.
    pub target_primaries: Option<Primaries>,
    /// Target color volume luminance range `(min, max)` in cd/m².
    pub target_luminance: Option<(f64, f64)>,
    /// Maximum content light level in cd/m², when non-zero.
    pub max_cll: Option<u32>,
    /// Maximum frame-average light level in cd/m², when non-zero.
    pub max_fall: Option<u32>,
}

impl ColorDescription {
    const OUTPUT: Self = Self {
        transfer: ProtocolTransfer::Standard(OUTPUT.transfer),
        primaries: OUTPUT.primaries,
        named: OUTPUT.named,
        luminances: OUTPUT.luminances,
        target_primaries: None,
        target_luminance: None,
        max_cll: None,
        max_fall: None,
    };

    fn windows_scrgb() -> Self {
        Self {
            transfer: ProtocolTransfer::Standard(TransferFunction::ExtLinear),
            primaries: NamedPrimaries::Srgb.primaries(),
            named: Some(NamedPrimaries::Srgb),
            luminances: Luminances::new(0.0, 80.0, 203.0),
            target_primaries: None,
            target_luminance: None,
            max_cll: None,
            max_fall: None,
        }
    }

    fn effective_peak(&self) -> Option<f64> {
        self.max_cll
            .map(f64::from)
            .or_else(|| self.target_luminance.map(|(_, max)| max))
    }

    /// Conversion from this image description to `target`, or `None` when the
    /// surface is already in `target`'s space.
    pub fn conversion_to(&self, target: &Target) -> Option<Conversion> {
        match self.transfer {
            ProtocolTransfer::Standard(transfer) => {
                let description = Description {
                    transfer,
                    primaries: self.primaries,
                    named: self.named,
                    luminances: self.luminances,
                    peak: self.effective_peak(),
                };
                target.conversion(Some(&description))
            }
            ProtocolTransfer::Hlg => Some(Conversion::between_hlg(
                &self.primaries,
                &self.luminances,
                self.effective_peak(),
                &target.description,
            )),
        }
    }
}

/// The color space a surface's content is in, double-buffered with the
/// rest of its state.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SurfaceColor {
    pub description: Option<ColorDescription>,
}

impl SurfaceColor {
    /// Conversion from this surface's color space (or default SDR) to `target`.
    pub fn conversion(&self, target: &Target) -> Option<Conversion> {
        match self.description {
            Some(description) => description.conversion_to(target),
            None => target.conversion(None),
        }
    }
}

impl Cacheable for SurfaceColor {
    fn commit(&mut self) -> Self {
        *self
    }
}

#[derive(Debug, Default)]
struct ShownOn(Mutex<Option<WeakOutput>>);

/// Keeps `output` as the one the surface shows on most.
pub fn shown_on(states: &SurfaceData, output: &Output) {
    let shown = states.data_map.get_or_insert(ShownOn::default);
    let mut kept = shown
        .0
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if kept.as_ref().is_none_or(|kept| kept != output) {
        *kept = Some(output.downgrade());
    }
}

fn shown_output(surface: &WlSurface) -> Option<Output> {
    with_states(surface, |states| {
        let shown = states.data_map.get::<ShownOn>()?;
        let kept = shown
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        kept.as_ref()?.upgrade()
    })
}

/// What clients follow of the outputs' color spaces, with the identity of
/// the description each was last told.
#[derive(Debug, Default)]
pub struct Followers {
    outputs: Vec<(WpColorManagementOutputV1, Option<WeakOutput>, u64)>,
    feedbacks: Vec<(WpColorManagementSurfaceFeedbackV1, Weak<WlSurface>, u64)>,
    told: VecDeque<(ColorDescription, u64)>,
}

fn identify(
    told: &mut VecDeque<(ColorDescription, u64)>,
    target: &Target,
    edid_primaries: Option<Primaries>,
) -> (ColorDescription, u64) {
    let description = told_as(target, edid_primaries);
    if description == ColorDescription::OUTPUT {
        return (description, OUTPUT_IDENTITY);
    }
    if let Some(&(_, identity)) = told.iter().find(|(kept, _)| *kept == description) {
        return (description, identity);
    }
    let identity = NEXT_IDENTITY.fetch_add(1, Ordering::Relaxed);
    if told.len() >= TOLD_KEPT {
        told.pop_front();
    }
    told.push_back((description, identity));
    (description, identity)
}

fn told_as(target: &Target, edid_primaries: Option<Primaries>) -> ColorDescription {
    let target_primaries = edid_primaries.filter(valid_mastering_primaries);
    if target.sdr.is_none() {
        return ColorDescription {
            target_primaries,
            ..ColorDescription::OUTPUT
        };
    }
    let drawn = target.description;
    let Luminances {
        min,
        max,
        reference,
    } = drawn.luminances;
    ColorDescription {
        transfer: ProtocolTransfer::Standard(TransferFunction::St2084Pq),
        primaries: drawn.primaries,
        named: drawn.named,
        // What PQ takes for the maximum, whatever is asked.
        luminances: Luminances::new(min, min + 10_000.0, reference),
        target_primaries,
        target_luminance: Some((min, max)),
        max_cll: None,
        max_fall: None,
    }
}

impl State {
    fn output_color(&self, output: Option<&Output>) -> (Target, Option<Primaries>) {
        match output {
            Some(output) => (self.backend.target(output), self.backend.primaries(output)),
            None => (Target::SDR, None),
        }
    }

    pub(crate) fn tell_colors(&mut self) {
        let mut followers = std::mem::take(&mut self.protocols.color_followers);
        let Followers {
            outputs,
            feedbacks,
            told,
        } = &mut followers;
        outputs.retain(|(resource, _, _)| resource.is_alive());
        feedbacks.retain(|(resource, _, _)| resource.is_alive());
        for (resource, output, kept) in outputs {
            let output = output.as_ref().and_then(WeakOutput::upgrade);
            let (target, primaries) = self.output_color(output.as_ref());
            let (_, identity) = identify(told, &target, primaries);
            if identity == *kept {
                continue;
            }
            *kept = identity;
            resource.image_description_changed();
            if let (Some(output), Some(client)) = (output, resource.client()) {
                for wl_output in output.client_outputs(&client) {
                    if wl_output.version() >= 2 {
                        wl_output.done();
                    }
                }
            }
        }
        for (resource, surface, kept) in feedbacks {
            let output = surface
                .upgrade()
                .ok()
                .and_then(|surface| shown_output(&surface));
            let (target, primaries) = self.output_color(output.as_ref());
            let (_, identity) = identify(told, &target, primaries);
            if identity == *kept {
                continue;
            }
            *kept = identity;
            if resource.version() >= 2 {
                resource.preferred_changed2((identity >> 32) as u32, identity as u32);
            } else {
                resource.preferred_changed(identity as u32);
            }
        }
        self.protocols.color_followers = followers;
    }
}

pub fn create_global(display: &DisplayHandle) {
    display.create_global::<State, WpColorManagerV1, _>(VERSION, ManagerGlobal);
}

fn transfer_functions(
    version: u32,
) -> Vec<(wp_color_manager_v1::TransferFunction, ProtocolTransfer)> {
    use wp_color_manager_v1::TransferFunction as Named;
    let mut named = vec![
        (
            Named::Bt1886,
            ProtocolTransfer::Standard(TransferFunction::Bt1886),
        ),
        (
            Named::Gamma22,
            ProtocolTransfer::Standard(TransferFunction::Gamma22),
        ),
        (
            Named::Gamma28,
            ProtocolTransfer::Standard(TransferFunction::Gamma28),
        ),
        (
            Named::ExtLinear,
            ProtocolTransfer::Standard(TransferFunction::ExtLinear),
        ),
        (
            Named::St2084Pq,
            ProtocolTransfer::Standard(TransferFunction::St2084Pq),
        ),
        (Named::Hlg, ProtocolTransfer::Hlg),
    ];
    // The piecewise sRGB curve is named differently since version 2.
    if version >= 2 {
        named.push((
            Named::CompoundPower24,
            ProtocolTransfer::Standard(TransferFunction::CompoundPower24),
        ));
    } else {
        named.push((
            Named::Srgb,
            ProtocolTransfer::Standard(TransferFunction::Srgb),
        ));
    }
    named
}

fn named_primaries(named: NamedPrimaries) -> wp_color_manager_v1::Primaries {
    use wp_color_manager_v1::Primaries as Named;
    match named {
        NamedPrimaries::Srgb => Named::Srgb,
        NamedPrimaries::PalM => Named::PalM,
        NamedPrimaries::Pal => Named::Pal,
        NamedPrimaries::Ntsc => Named::Ntsc,
        NamedPrimaries::GenericFilm => Named::GenericFilm,
        NamedPrimaries::Bt2020 => Named::Bt2020,
        NamedPrimaries::DciP3 => Named::DciP3,
        NamedPrimaries::DisplayP3 => Named::DisplayP3,
        NamedPrimaries::AdobeRgb => Named::AdobeRgb,
    }
}

#[derive(Debug)]
struct ManagerGlobal;

impl Binds<WpColorManagerV1> for ManagerGlobal {
    fn bind(
        &self,
        _state: &mut State,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<WpColorManagerV1>,
        data_init: &mut DataInit<'_, State>,
    ) {
        use wp_color_manager_v1::Feature;
        let manager = data_init.init(resource, Manager);
        manager.supported_intent(wp_color_manager_v1::RenderIntent::Perceptual);
        for feature in [
            Feature::Parametric,
            Feature::SetPrimaries,
            Feature::SetTfPower,
            Feature::SetLuminances,
            Feature::SetMasteringDisplayPrimaries,
            Feature::ExtendedTargetVolume,
            Feature::WindowsScrgb,
        ] {
            manager.supported_feature(feature);
        }
        for (named, _) in transfer_functions(manager.version()) {
            manager.supported_tf_named(named);
        }
        for named in NamedPrimaries::ALL {
            manager.supported_primaries_named(named_primaries(named));
        }
        manager.done();
    }

    fn can_view(&self, _client: &Client) -> bool {
        true
    }
}

#[derive(Debug)]
struct Manager;

impl Requests<WpColorManagerV1> for Manager {
    fn request(
        &self,
        state: &mut State,
        _client: &Client,
        resource: &WpColorManagerV1,
        request: wp_color_manager_v1::Request,
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        use wp_color_manager_v1::Request;
        match request {
            Request::GetOutput { id, output } => {
                let output = Output::from_resource(&output);
                let (target, primaries) = state.output_color(output.as_ref());
                let (_, identity) = identify(
                    &mut state.protocols.color_followers.told,
                    &target,
                    primaries,
                );
                let resource = data_init.init(id, OutputColor);
                let weak = output.as_ref().map(Output::downgrade);
                state
                    .protocols
                    .color_followers
                    .outputs
                    .push((resource, weak, identity));
            }
            Request::GetSurface { id, surface } => {
                let object = data_init.init(id, SurfaceObject(surface.downgrade()));
                if !attach(&surface, &object) {
                    resource.post_error(
                        wp_color_manager_v1::Error::SurfaceExists,
                        "the surface has its color managed already",
                    );
                }
            }
            Request::GetSurfaceFeedback { id, surface } => {
                let (target, primaries) = state.output_color(shown_output(&surface).as_ref());
                let (_, identity) = identify(
                    &mut state.protocols.color_followers.told,
                    &target,
                    primaries,
                );
                let resource = data_init.init(id, Feedback(surface.downgrade()));
                state.protocols.color_followers.feedbacks.push((
                    resource,
                    surface.downgrade(),
                    identity,
                ));
            }
            Request::CreateParametricCreator { obj } => {
                data_init.init(obj, Creator::new());
            }
            Request::CreateWindowsScrgb { image_description } => {
                let object = data_init.init(
                    image_description,
                    Record {
                        description: Some(ColorDescription::windows_scrgb()),
                        informative: false,
                    },
                );
                ready(&object, NEXT_IDENTITY.fetch_add(1, Ordering::Relaxed));
            }
            Request::CreateIccCreator { .. } => {
                resource.post_error(
                    wp_color_manager_v1::Error::UnsupportedFeature,
                    "ICC image descriptions are not supported",
                );
            }
            Request::GetImageDescription {
                image_description, ..
            } => {
                // References come from other extensions, none of which are
                // offered.
                fail_description(
                    image_description,
                    data_init,
                    wp_image_description_v1::Cause::Unsupported,
                    "no image description is known by reference",
                );
            }
            _ => {}
        }
    }
}

#[derive(Debug)]
struct Record {
    description: Option<ColorDescription>,
    informative: bool,
}

fn fail_description(
    id: New<WpImageDescriptionV1>,
    data_init: &mut DataInit<'_, State>,
    cause: wp_image_description_v1::Cause,
    message: &str,
) {
    let description = data_init.init(
        id,
        Record {
            description: None,
            informative: false,
        },
    );
    description.failed(cause, message.to_owned());
}

fn output_description(
    state: &mut State,
    target: &Target,
    edid_primaries: Option<Primaries>,
    data_init: &mut DataInit<'_, State>,
    id: New<WpImageDescriptionV1>,
) {
    let (description, identity) = identify(
        &mut state.protocols.color_followers.told,
        target,
        edid_primaries,
    );
    let object = data_init.init(
        id,
        Record {
            description: Some(description),
            informative: true,
        },
    );
    ready(&object, identity);
}

fn ready(description: &WpImageDescriptionV1, identity: u64) {
    if description.version() >= 2 {
        description.ready2((identity >> 32) as u32, identity as u32);
    } else {
        description.ready(identity as u32);
    }
}

impl Requests<WpImageDescriptionV1> for Record {
    fn request(
        &self,
        state: &mut State,
        _client: &Client,
        resource: &WpImageDescriptionV1,
        request: wp_image_description_v1::Request,
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        let wp_image_description_v1::Request::GetInformation { information } = request else {
            return;
        };
        let Some(description) = self.description.filter(|_| self.informative) else {
            resource.post_error(
                wp_image_description_v1::Error::NoInformation,
                "the image description does not tell what it is",
            );
            return;
        };
        let info = data_init.init(information, Info);
        // Done destroys the object, which may be only once the request that
        // made it is through.
        state
            .loop_handle
            .insert_idle(move |_| tell(&info, &description));
    }
}

#[derive(Debug)]
struct Info;

impl Requests<WpImageDescriptionInfoV1> for Info {
    fn request(
        &self,
        _state: &mut State,
        _client: &Client,
        _resource: &WpImageDescriptionInfoV1,
        _request: <WpImageDescriptionInfoV1 as Resource>::Request,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
    }
}

fn encoded_primaries(primaries: Primaries) -> [i32; 8] {
    let million = |value: f64| (value * 1_000_000.0).round() as i32;
    let Primaries {
        red,
        green,
        blue,
        white,
    } = primaries;
    [
        red.0, red.1, green.0, green.1, blue.0, blue.1, white.0, white.1,
    ]
    .map(million)
}

fn tell(info: &WpImageDescriptionInfoV1, description: &ColorDescription) {
    let [rx, ry, gx, gy, bx, by, wx, wy] = encoded_primaries(description.primaries);
    info.primaries(rx, ry, gx, gy, bx, by, wx, wy);
    if let Some(named) = description.named {
        info.primaries_named(named_primaries(named));
    }
    if let ProtocolTransfer::Standard(TransferFunction::Power(exponent)) = description.transfer {
        info.tf_power((exponent * 10_000.0).round() as u32);
    } else if let Some((named, _)) = transfer_functions(info.version())
        .into_iter()
        .find(|&(_, transfer)| transfer == description.transfer)
    {
        info.tf_named(named);
    }
    let Luminances {
        min,
        max,
        reference,
    } = description.luminances;
    let min_scaled = (min * 10_000.0).round() as u32;
    info.luminances(min_scaled, max.round() as u32, reference.round() as u32);
    let [trx, try_, tgx, tgy, tbx, tby, twx, twy] = encoded_primaries(
        description
            .target_primaries
            .unwrap_or(description.primaries),
    );
    info.target_primaries(trx, try_, tgx, tgy, tbx, tby, twx, twy);
    let (target_min, target_max) = description.target_luminance.unwrap_or((min, max));
    info.target_luminance(
        (target_min * 10_000.0).round() as u32,
        target_max.round() as u32,
    );
    if let Some(cll) = description.max_cll {
        info.target_max_cll(cll);
    }
    if let Some(fall) = description.max_fall {
        info.target_max_fall(fall);
    }
    info.done();
}

#[derive(Debug)]
struct OutputColor;

impl Requests<WpColorManagementOutputV1> for OutputColor {
    fn request(
        &self,
        state: &mut State,
        _client: &Client,
        resource: &WpColorManagementOutputV1,
        request: wp_color_management_output_v1::Request,
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        if let wp_color_management_output_v1::Request::GetImageDescription { image_description } =
            request
        {
            let output = state
                .protocols
                .color_followers
                .outputs
                .iter()
                .find(|(followed, _, _)| followed == resource)
                .and_then(|(_, output, _)| output.as_ref()?.upgrade());
            let Some(output) = output else {
                fail_description(
                    image_description,
                    data_init,
                    wp_image_description_v1::Cause::NoOutput,
                    "the output is no longer available",
                );
                return;
            };
            let (target, primaries) = state.output_color(Some(&output));
            output_description(state, &target, primaries, data_init, image_description);
        }
    }
}

#[derive(Debug)]
struct SurfaceObject(Weak<WlSurface>);

impl Requests<WpColorManagementSurfaceV1> for SurfaceObject {
    fn request(
        &self,
        _state: &mut State,
        _client: &Client,
        resource: &WpColorManagementSurfaceV1,
        request: wp_color_management_surface_v1::Request,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        use wp_color_management_surface_v1::{Error, Request};
        let Ok(surface) = self.0.upgrade() else {
            if !matches!(request, Request::Destroy) {
                resource.post_error(Error::Inert, "the surface is gone");
            }
            return;
        };
        let color = match request {
            Request::SetImageDescription {
                image_description,
                render_intent,
            } => {
                if render_intent != WEnum::Value(wp_color_manager_v1::RenderIntent::Perceptual) {
                    resource.post_error(Error::RenderIntent, "only perceptual is supported");
                    return;
                }
                let Some(description) = image_description
                    .data::<Record>()
                    .and_then(|record| record.description)
                else {
                    resource.post_error(Error::ImageDescription, "the image description failed");
                    return;
                };
                SurfaceColor {
                    description: Some(description),
                }
            }
            Request::UnsetImageDescription | Request::Destroy => SurfaceColor::default(),
            _ => return,
        };
        with_states(&surface, |states| {
            *states.cached_state.get::<SurfaceColor>().pending() = color;
        });
    }

    fn destroyed(
        &self,
        _state: &mut State,
        _client: ClientId,
        _resource: &WpColorManagementSurfaceV1,
    ) {
        if let Ok(surface) = self.0.upgrade() {
            with_states(&surface, |states| {
                if attached::<WpColorManagementSurfaceV1>(states).is_none() {
                    *states.cached_state.get::<SurfaceColor>().pending() = SurfaceColor::default();
                }
            });
        }
    }
}

#[derive(Debug)]
struct Feedback(Weak<WlSurface>);

impl Requests<WpColorManagementSurfaceFeedbackV1> for Feedback {
    fn request(
        &self,
        state: &mut State,
        _client: &Client,
        resource: &WpColorManagementSurfaceFeedbackV1,
        request: wp_color_management_surface_feedback_v1::Request,
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        use wp_color_management_surface_feedback_v1::{Error, Request};
        let (Request::GetPreferred {
            image_description: id,
        }
        | Request::GetPreferredParametric {
            image_description: id,
        }) = request
        else {
            return;
        };
        let Ok(surface) = self.0.upgrade() else {
            resource.post_error(Error::Inert, "the surface is gone");
            return;
        };
        let (target, primaries) = state.output_color(shown_output(&surface).as_ref());
        output_description(state, &target, primaries, data_init, id);
    }
}

#[cfg(test)]
mod tests;
