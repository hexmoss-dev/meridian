//! `color-management-v1`: clients say what color space their surfaces are
//! in, from parameters, and learn what outputs show: sRGB, or for one in HDR
//! the PQ signal it takes, SDR white at reference and its peak as target.
//! Each surface is best drawn in the space of the output it shows on most.
//! Surfaces in another space than the output's are converted as they are
//! drawn.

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
    wp_image_description_creator_params_v1::{self, WpImageDescriptionCreatorParamsV1},
    wp_image_description_info_v1::WpImageDescriptionInfoV1,
    wp_image_description_v1::{self, WpImageDescriptionV1},
};
use wayland_server::{
    Client, DataInit, DisplayHandle, New, Resource, WEnum, Weak, backend::ClientId,
    protocol::wl_surface::WlSurface,
};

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
        let mut followers = std::mem::take(&mut self.color_followers);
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
        self.color_followers = followers;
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
                let (_, identity) = identify(&mut state.color_followers.told, &target, primaries);
                let resource = data_init.init(id, OutputColor);
                let weak = output.as_ref().map(Output::downgrade);
                state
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
                let (_, identity) = identify(&mut state.color_followers.told, &target, primaries);
                let resource = data_init.init(id, Feedback(surface.downgrade()));
                state
                    .color_followers
                    .feedbacks
                    .push((resource, surface.downgrade(), identity));
            }
            Request::CreateParametricCreator { obj } => {
                data_init.init(obj, Creator(Mutex::new(Params::default())));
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
    let (description, identity) = identify(&mut state.color_followers.told, target, edid_primaries);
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

#[derive(Debug, Default, Clone, Copy)]
struct Params {
    transfer: Option<ProtocolTransfer>,
    primaries: Option<(Primaries, Option<NamedPrimaries>)>,
    luminances: Option<Luminances>,
    mastering_primaries: Option<Primaries>,
    mastering_luminance: Option<(f64, f64)>,
    max_cll: Option<u32>,
    max_fall: Option<u32>,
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

    fn build_description(&self) -> Result<ColorDescription, &'static str> {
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

fn valid_mastering_primaries(primaries: &Primaries) -> bool {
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
struct Creator(Mutex<Params>);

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

fn light_levels_fit(params: &Params, version: u32) -> bool {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_display_in_hdr_is_told_as_pq_with_its_peak_as_target() {
        let target = Target::of(Description::hdr(0.013, 427.0, 203.0));
        let told = told_as(&target, None);
        assert_eq!(
            told.transfer,
            ProtocolTransfer::Standard(TransferFunction::St2084Pq)
        );
        assert_eq!(told.named, Some(NamedPrimaries::Bt2020));
        assert!((told.luminances.reference - 203.0).abs() < 1e-9);
        assert_eq!(told.target_luminance, Some((0.013, 427.0)));
        assert_eq!(told.effective_peak(), Some(427.0));
        // Drawn in the space it is told as, a surface is not tone mapped:
        // 400 cd/m² shows as 400.
        let conversion = told.conversion_to(&target).expect("PQ is converted");
        let encoded = super::super::pq_encoded(400.0 / 10_000.0) as f32;
        let shown = conversion.apply([encoded, encoded, encoded, 1.0])[0];
        let light = 0.013 + (427.0 - 0.013) * f64::from(shown).powf(2.2);
        assert!((light - 400.0).abs() < 2.0, "{light}");
    }

    #[test]
    fn the_same_description_keeps_its_identity_and_sdr_has_its_own() {
        let mut told = VecDeque::new();
        let hdr = Target::of(Description::hdr(0.0, 600.0, 203.0));
        let first = identify(&mut told, &hdr, None).1;
        assert_eq!(identify(&mut told, &hdr, None).1, first);
        assert_ne!(first, OUTPUT_IDENTITY);
        assert_eq!(identify(&mut told, &Target::SDR, None).1, OUTPUT_IDENTITY);
        for peak in 0..40 {
            identify(
                &mut told,
                &Target::of(Description::hdr(0.0, f64::from(peak) + 300.0, 203.0)),
                None,
            );
        }
        assert_eq!(told.len(), TOLD_KEPT);
    }

    #[test]
    fn the_oldest_told_description_is_evicted_first() {
        let mut told = VecDeque::new();
        let target = |peak: u32| Target::of(Description::hdr(0.0, f64::from(peak) + 300.0, 203.0));
        let ids: Vec<u64> = (0..=TOLD_KEPT)
            .map(|peak| identify(&mut told, &target(peak as u32), None).1)
            .collect();
        assert_eq!(told.len(), TOLD_KEPT);
        for (offset, &expected) in ids[1..].iter().enumerate() {
            assert_eq!(
                identify(&mut told, &target((offset + 1) as u32), None).1,
                expected
            );
        }
        assert_ne!(identify(&mut told, &target(0), None).1, ids[0]);
    }

    #[test]
    fn edid_primaries_become_target_primaries_and_fall_back_when_absent_or_invalid() {
        let p3 = NamedPrimaries::DisplayP3.primaries();
        let hdr = Target::of(Description::hdr(0.013, 427.0, 203.0));

        let with_edid = told_as(&hdr, Some(p3));
        assert_eq!(with_edid.primaries, NamedPrimaries::Bt2020.primaries());
        assert_eq!(with_edid.named, Some(NamedPrimaries::Bt2020));
        assert_eq!(with_edid.target_primaries, Some(p3));

        let without_edid = told_as(&hdr, None);
        assert_eq!(without_edid.target_primaries, None);

        let invalid = Primaries {
            red: (0.7, 0.7),
            ..p3
        };
        assert_eq!(told_as(&hdr, Some(invalid)).target_primaries, None);

        let mut told = VecDeque::new();
        let sdr_edid_id = identify(&mut told, &Target::SDR, Some(p3)).1;
        assert_ne!(sdr_edid_id, OUTPUT_IDENTITY);
        assert_eq!(told_as(&Target::SDR, Some(p3)).target_primaries, Some(p3));
    }

    #[test]
    fn windows_scrgb_maps_eighty_and_reference_white_and_extended_highlights() {
        let scrgb = ColorDescription::windows_scrgb();
        let hdr = Target::of(Description::hdr(0.013, 427.0, 203.0));
        let conversion = scrgb.conversion_to(&hdr).expect("scRGB converts to HDR");

        let eighty = conversion.apply([1.0, 1.0, 1.0, 1.0])[0];
        let eighty_nits = 0.013 + (427.0 - 0.013) * f64::from(eighty).powf(2.2);
        assert!(
            (eighty_nits - 80.0).abs() < 2.0,
            "80 nit check: {eighty_nits}"
        );

        let white = conversion.apply([2.5375, 2.5375, 2.5375, 1.0])[0];
        let white_nits = 0.013 + (427.0 - 0.013) * f64::from(white).powf(2.2);
        assert!(
            (white_nits - 203.0).abs() < 2.0,
            "203 nit reference white check: {white_nits}"
        );

        let mid = conversion.apply([5.0, 5.0, 5.0, 1.0])[0];
        let peak = conversion.apply([125.0, 125.0, 125.0, 1.0])[0];
        assert!(mid < peak && peak <= 1.0, "mid={mid}, peak={peak}");
    }

    #[test]
    fn params_preserve_mastering_metadata_and_reject_invalid_mastering_primaries() {
        let p3 = NamedPrimaries::DisplayP3.primaries();
        let params = Params {
            transfer: Some(ProtocolTransfer::Standard(TransferFunction::St2084Pq)),
            primaries: Some((
                NamedPrimaries::Bt2020.primaries(),
                Some(NamedPrimaries::Bt2020),
            )),
            luminances: None,
            mastering_primaries: Some(p3),
            mastering_luminance: Some((0.005, 1000.0)),
            max_cll: Some(800),
            max_fall: Some(300),
        };
        let built = params.build_description().expect("valid mastering params");
        assert_eq!(built.target_primaries, Some(p3));
        assert_eq!(built.target_luminance, Some((0.005, 1000.0)));
        assert_eq!(built.max_cll, Some(800));
        assert_eq!(built.max_fall, Some(300));
        assert_eq!(built.effective_peak(), Some(800.0));

        for named in NamedPrimaries::ALL {
            assert!(valid_mastering_primaries(&named.primaries()), "{named:?}");
        }
        for bad in [
            Primaries {
                red: (-0.1, 0.33),
                ..p3
            },
            Primaries {
                red: (0.7, 0.6),
                ..p3
            },
            Primaries {
                red: (0.2, 0.2),
                green: (0.3, 0.3),
                blue: (0.4, 0.4),
                white: p3.white,
            },
            Primaries {
                white: (0.9, 0.05),
                ..p3
            },
        ] {
            assert!(!valid_mastering_primaries(&bad), "accepted {bad:?}");
            let invalid = Params {
                mastering_primaries: Some(bad),
                ..params
            };
            assert!(invalid.build_description().is_err());
        }
    }

    #[test]
    fn hlg_description_uses_bt2100_defaults_and_converts_reference_white() {
        let params = Params {
            transfer: Some(ProtocolTransfer::Hlg),
            primaries: Some((
                NamedPrimaries::Bt2020.primaries(),
                Some(NamedPrimaries::Bt2020),
            )),
            ..Params::default()
        };
        let built = params.build_description().expect("valid HLG params");
        assert_eq!(built.transfer, ProtocolTransfer::Hlg);
        assert_eq!(built.luminances, HLG_DEFAULT_LUMINANCES);

        let hdr = Target::of(Description::hdr(0.013, 427.0, 203.0));
        let conversion = built.conversion_to(&hdr).expect("HLG converts to HDR");
        let ref_white = conversion.apply([0.75, 0.75, 0.75, 1.0])[0];
        let nits = 0.013 + (427.0 - 0.013) * f64::from(ref_white).powf(2.2);
        assert!(
            (nits - 203.0).abs() < 4.0,
            "HLG 75% signal must map near 203 cd/m² reference white, got {nits}"
        );
        let peak = conversion.apply([1.0, 1.0, 1.0, 1.0])[0];
        assert!(
            peak > ref_white && peak <= 1.0,
            "ref={ref_white}, peak={peak}"
        );
    }

    #[test]
    fn zero_max_cll_and_max_fall_are_treated_as_unspecified_in_v1() {
        let params = |max_cll, max_fall| Params {
            mastering_luminance: Some((0.0, 1000.0)),
            max_cll,
            max_fall,
            ..Params::default()
        };
        assert!(light_levels_fit(&params(Some(0), Some(0)), 1));
        assert!(light_levels_fit(&params(Some(0), Some(400)), 1));
        assert!(light_levels_fit(&params(Some(1000), Some(0)), 1));
        assert!(!light_levels_fit(&params(Some(400), Some(500)), 1));
        assert!(!light_levels_fit(&params(Some(1200), Some(400)), 1));
        assert!(light_levels_fit(&params(Some(1200), Some(400)), 2));
    }
}
