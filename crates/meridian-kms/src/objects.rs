//! The connectors, CRTCs and planes of a card, as they are when read.

use drm::control::{Device as _, Mode, PlaneType, connector, crtc, framebuffer, plane};

use crate::{
    Device, KmsError, Props,
    formats::{self, Format, MOD_INVALID},
};

/// What a forced probe of a connector returned.
#[derive(Debug, Clone)]
pub struct ProbedConnector {
    pub connected: bool,
    pub modes: Vec<Mode>,
    pub size: Option<(u32, u32)>,
    pub subpixel: connector::SubPixel,
    pub props: Props,
}

/// Everything on a card a display is driven through.
#[derive(Debug, Clone, Default)]
pub struct Objects {
    pub connectors: Vec<Connector>,
    /// In the card's order, which possible-CRTC masks count bits in.
    pub crtcs: Vec<Crtc>,
    pub planes: Vec<Plane>,
}

#[derive(Debug, Clone)]
pub struct Connector {
    pub handle: connector::Handle,
    /// As userspace names it: `DP-1`, `HDMI-A-2`.
    pub name: String,
    pub connected: bool,
    pub modes: Vec<Mode>,
    /// The CRTCs any of its encoders can be driven by, a bit each by index.
    pub possible_crtcs: u32,
    /// The CRTC driving it now, if any.
    pub crtc: Option<crtc::Handle>,
    /// Its physical size in millimetres, when the display says.
    pub size: Option<(u32, u32)>,
    pub subpixel: connector::SubPixel,
    pub props: Props,
}

impl Connector {
    /// Whether this connector is reserved for a non-desktop device such as a headset.
    pub fn non_desktop(&self) -> bool {
        self.props.value("non-desktop") == Some(1)
    }

    /// Whether its display can follow a variable refresh rate.
    pub fn vrr_capable(&self) -> bool {
        self.props.value("vrr_capable") == Some(1)
    }

    /// Applies a forced probe to this connector, keeping prior modes when the
    /// probe returned none.
    pub fn apply_probe(&mut self, probed: ProbedConnector) {
        self.connected = probed.connected;
        if !probed.modes.is_empty() {
            self.modes = probed.modes;
        }
        self.size = probed.size;
        self.subpixel = probed.subpixel;
        self.props = probed.props;
    }
}

#[derive(Debug, Clone)]
pub struct Crtc {
    pub handle: crtc::Handle,
    pub index: usize,
    /// The mode it shows, lit.
    pub mode: Option<Mode>,
    pub framebuffer: Option<framebuffer::Handle>,
    /// How many entries its legacy gamma ramps have.
    pub gamma_length: u32,
    pub props: Props,
}

impl Crtc {
    pub fn bit(&self) -> u32 {
        1 << self.index
    }
}

#[derive(Debug, Clone)]
pub struct Plane {
    pub handle: plane::Handle,
    pub kind: PlaneType,
    /// The CRTCs it can show on, a bit each by index.
    pub possible_crtcs: u32,
    pub crtc: Option<crtc::Handle>,
    pub framebuffer: Option<framebuffer::Handle>,
    /// What it scans out; with `MOD_INVALID` alone where the driver lists
    /// no modifiers.
    pub formats: Vec<Format>,
    /// Those it flips to at once, without waiting for the refresh; none
    /// where the card does not say.
    pub async_formats: Option<Vec<Format>>,
    pub props: Props,
}

impl Plane {
    pub fn shows_on(&self, crtc: &Crtc) -> bool {
        self.possible_crtcs & crtc.bit() != 0
    }

    pub fn takes(&self, format: Format) -> bool {
        self.formats.binary_search(&format).is_ok()
    }

    /// Whether it may flip to a buffer of `format` at once: where the card
    /// does not say, only a commit tells.
    pub fn flips_at_once(&self, format: Format) -> bool {
        self.async_formats
            .as_ref()
            .is_none_or(|formats| formats.binary_search(&format).is_ok())
    }
}

impl Device {
    /// Reads every connector, CRTC and plane.
    ///
    /// # Errors
    /// When the card cannot be read.
    pub fn objects(&self) -> Result<Objects, KmsError> {
        let card = self.card();
        let resources = card
            .resource_handles()
            .map_err(|error| KmsError::Call("listing the card's objects", error))?;
        let crtc_bits = |crtcs: &[crtc::Handle]| {
            crtcs
                .iter()
                .filter_map(|crtc| resources.crtcs().iter().position(|known| known == crtc))
                .fold(0, |bits, index| bits | (1 << index))
        };

        let mut crtcs = Vec::new();
        for (index, &handle) in resources.crtcs().iter().enumerate() {
            let info = card
                .get_crtc(handle)
                .map_err(|error| KmsError::Call("reading a CRTC", error))?;
            crtcs.push(Crtc {
                handle,
                index,
                mode: info.mode(),
                framebuffer: info.framebuffer(),
                gamma_length: info.gamma_length(),
                props: self.props(handle)?,
            });
        }

        let mut connectors = Vec::new();
        for &handle in resources.connectors() {
            // Without forcing a probe, which can take a display's link down
            // for a moment: a connector about to be driven is probed alone
            // (`probe_connector`).
            let info = card
                .get_connector(handle, false)
                .map_err(|error| KmsError::Call("reading a connector", error))?;
            let mut possible = 0;
            let mut crtc = None;
            for &encoder in info.encoders() {
                let Ok(encoder_info) = card.get_encoder(encoder) else {
                    continue;
                };
                possible |= crtc_bits(&resources.filter_crtcs(encoder_info.possible_crtcs()));
                if info.current_encoder() == Some(encoder) {
                    crtc = encoder_info.crtc();
                }
            }
            connectors.push(Connector {
                handle,
                name: format!("{}-{}", info.interface().as_str(), info.interface_id()),
                connected: info.state() == connector::State::Connected,
                modes: info.modes().to_vec(),
                possible_crtcs: possible,
                crtc,
                size: info.size(),
                subpixel: info.subpixel(),
                props: self.props(handle)?,
            });
        }

        let mut planes = Vec::new();
        let handles = card
            .plane_handles()
            .map_err(|error| KmsError::Call("listing the planes", error))?;
        for handle in handles {
            let info = card
                .get_plane(handle)
                .map_err(|error| KmsError::Call("reading a plane", error))?;
            let props = self.props(handle)?;
            let kind = match props.value("type") {
                Some(value) if value == PlaneType::Primary as u64 => PlaneType::Primary,
                Some(value) if value == PlaneType::Cursor as u64 => PlaneType::Cursor,
                _ => PlaneType::Overlay,
            };
            let async_formats = self.formats_in(&props, "IN_FORMATS_ASYNC");
            let formats = self.formats_in(&props, "IN_FORMATS").unwrap_or_else(|| {
                let mut formats: Vec<Format> = info
                    .formats()
                    .iter()
                    .map(|&fourcc| Format {
                        fourcc,
                        modifier: MOD_INVALID,
                    })
                    .collect();
                formats.sort_unstable();
                formats
            });
            planes.push(Plane {
                handle,
                kind,
                possible_crtcs: crtc_bits(&resources.filter_crtcs(info.possible_crtcs())),
                crtc: info.crtc(),
                framebuffer: info.framebuffer(),
                formats,
                async_formats,
                props,
            });
        }

        Ok(Objects {
            connectors,
            crtcs,
            planes,
        })
    }

    /// Forces a connector probe and reads its refreshed state and properties,
    /// including EDID and capabilities populated by the probe.
    ///
    /// # Errors
    /// When the card cannot be read.
    pub fn probe_connector(&self, handle: connector::Handle) -> Result<ProbedConnector, KmsError> {
        let info = self
            .card()
            .get_connector(handle, true)
            .map_err(|error| KmsError::Call("probing a connector", error))?;
        let props = self.props(handle)?;
        Ok(ProbedConnector {
            connected: info.state() == connector::State::Connected,
            modes: info.modes().to_vec(),
            size: info.size(),
            subpixel: info.subpixel(),
            props,
        })
    }

    fn formats_in(&self, props: &Props, name: &str) -> Option<Vec<Format>> {
        props
            .value(name)
            .filter(|&blob| blob != 0)
            .and_then(|blob| self.blob_bytes(blob).ok())
            .and_then(|bytes| formats::in_formats(&bytes))
    }

    /// The EDID a connector's display sent, if any.
    pub fn edid(&self, connector: &Connector) -> Option<Vec<u8>> {
        let blob = connector.props.value("EDID").filter(|&blob| blob != 0)?;
        self.blob_bytes(blob).ok()
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU32;

    use drm::control::{connector, property};

    use super::{Connector, ProbedConnector};
    use crate::{Prop, Props};

    fn blob_prop(handle: u32, name: &str, value: u64) -> Prop {
        Prop {
            name: name.to_owned(),
            handle: property::Handle::from(NonZeroU32::new(handle).expect("non-zero handle")),
            value,
            kind: property::ValueType::Blob,
            mutable: false,
        }
    }

    #[test]
    fn probing_a_connector_refreshes_props_size_subpixel_and_connection() {
        let mut connector = Connector {
            handle: connector::Handle::from(NonZeroU32::new(1).expect("non-zero handle")),
            name: "DP-1".to_owned(),
            connected: true,
            modes: Vec::new(),
            possible_crtcs: 1,
            crtc: None,
            size: None,
            subpixel: connector::SubPixel::Unknown,
            props: Props::from(vec![blob_prop(10, "EDID", 0)]),
        };

        connector.apply_probe(ProbedConnector {
            connected: true,
            modes: Vec::new(),
            size: Some((600, 340)),
            subpixel: connector::SubPixel::HorizontalRgb,
            props: Props::from(vec![
                blob_prop(10, "EDID", 177),
                blob_prop(11, "HDR_OUTPUT_METADATA", 0),
            ]),
        });

        assert!(connector.connected);
        assert_eq!(connector.size, Some((600, 340)));
        assert_eq!(connector.subpixel, connector::SubPixel::HorizontalRgb);
        assert_eq!(connector.props.value("EDID"), Some(177));
        assert!(connector.props.get("HDR_OUTPUT_METADATA").is_some());

        connector.apply_probe(ProbedConnector {
            connected: false,
            modes: Vec::new(),
            size: None,
            subpixel: connector::SubPixel::Unknown,
            props: Props::default(),
        });
        assert!(!connector.connected);
    }
}
