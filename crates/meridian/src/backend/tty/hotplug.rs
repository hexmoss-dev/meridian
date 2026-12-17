use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use anyhow::{Context, anyhow};
use libdisplay_info::info::Info;
use meridian_kms::{
    self as kms, Connector, Crtc, Objects, Plane,
    drm::{
        control::{ModeTypeFlags, PlaneType, connector, crtc, plane},
        node::{DrmNode, NodeType},
    },
};
use tracing::{info, warn};

use super::super::signal;
use super::{
    EIGHT_BIT_FORMATS, TEN_BIT_FORMATS, Tty,
    color::{adopt, connect_ten_bit_bpc_range, with_ten_bit_bpc},
    committer::Committer,
    lease::Lendable,
    overlay::{AssignedZpos, Overlay, Zpos, choose_zpos},
    screen::{Screen, ScreenHdr},
};
use crate::{
    geometry::Transform,
    outputs::{Mode, Output, PhysicalProperties},
};

impl Tty {
    fn connect(&mut self, objects: &Objects, connector: &Connector, crtc: &Crtc) -> Option<Output> {
        let name = connector.name.clone();
        if connector.non_desktop() {
            info!(
                name,
                "a display not for the desktop is left for clients to lease"
            );
            return None;
        }
        let plane = self.primary_plane(objects, crtc)?;
        let modes = &connector.modes;
        let shown = (connector.crtc == Some(crtc.handle))
            .then_some(crtc.mode)
            .flatten();
        let preferred = modes
            .iter()
            .find(|mode| mode.mode_type().contains(ModeTypeFlags::PREFERRED))
            .or_else(|| modes.first())
            .copied()?;
        // The shown mode itself, since a listed twin can differ in flags
        // enough to need a modeset.
        let initial = shown
            .filter(|&shown| {
                modes
                    .iter()
                    .any(|&mode| Mode::from(mode) == Mode::from(shown))
            })
            .unwrap_or(preferred);
        let edid_bytes = self.device.edid(connector);
        let info = edid_bytes
            .as_deref()
            .and_then(|bytes| Info::parse_edid(bytes).ok());
        let (make, product, serial) = info
            .as_ref()
            .map(|info| (info.make(), info.model(), info.serial()))
            .unwrap_or_default();
        let named = |text: Option<String>| text.unwrap_or_else(|| "Unknown".to_owned());
        let (width, height) = connector.size.unwrap_or((0, 0));
        let output = Output::new(
            name,
            PhysicalProperties {
                size: (width.cast_signed(), height.cast_signed()).into(),
                subpixel: connector.subpixel.into(),
                make: named(make),
                model: named(product),
                serial_number: named(serial),
            },
        );
        for &mode in modes {
            output.add_mode(mode.into());
        }
        output.set_preferred(preferred.into());
        output.change_current_state(Some(initial.into()), Some(Transform::Normal), None, None);
        let left_lit = objects
            .planes
            .iter()
            .filter(|lit| {
                lit.handle != plane.handle
                    && lit.crtc == Some(crtc.handle)
                    && lit.framebuffer.is_some()
            })
            .cloned()
            .collect();
        let mut screen = Screen::new(
            output.clone(),
            (connector.clone(), crtc.clone(), plane),
            left_lit,
            initial,
            longest_wait(info.as_ref()),
            self.committer(crtc),
        );
        let takes_ten = info
            .as_ref()
            .is_some_and(|parsed| takes_ten_bits(parsed, edid_bytes.as_deref().unwrap_or(&[])));
        let ask = self.session.is_active();
        let ten_bit = self.init_screen_swapchain(&mut screen, takes_ten, ask)?;
        screen.ten_bit = ten_bit.then_some(true);
        screen.primaries = info.as_ref().and_then(signal::display_primaries);
        screen.hdr = screen
            .ten_bit
            .and(info.as_ref())
            .and_then(|info| signal::hdr_info(info, connector, crtc))
            .map(|info| ScreenHdr {
                info,
                peak: None,
                on: false,
                picture: 1.0,
            });
        screen.scanout = self
            .gpu
            .scanout_feedback(self.card, &screen.plane_formats());
        if let Some(plane) = cursor_plane(objects, crtc, &self.screens) {
            screen.take_cursor_plane(&self.device, &mut self.gpu, plane);
        }
        // One each, for every display to have one where the card has few.
        if let Some((plane, zpos)) = overlay_plane(objects, crtc, &screen, &self.screens) {
            screen.overlays.push(Overlay::new(plane, zpos));
        }
        adopt(&mut screen, self.sdr_white, self.warmth);
        self.screens.push(screen);
        Some(output)
    }

    fn init_screen_swapchain(
        &mut self,
        screen: &mut Screen,
        takes_ten: bool,
        ask: bool,
    ) -> Option<bool> {
        let ten_bit = if takes_ten && self.gpu.node().is_some() {
            let range = connect_ten_bit_bpc_range(&screen.connector.props);
            match with_ten_bit_bpc(
                screen,
                |target| &mut target.wanted.max_bpc,
                range,
                true,
                |target| {
                    target.make_swapchain(&self.device, &mut self.gpu, &TEN_BIT_FORMATS[..2], ask)
                },
            ) {
                Ok(()) => true,
                Err(error) => {
                    warn!(
                        "{} could not use 10-bit scanout, falling back to 8-bit: {error:#}",
                        screen.output.name()
                    );
                    false
                }
            }
        } else {
            false
        };
        if !ten_bit
            && let Err(error) =
                screen.make_swapchain(&self.device, &mut self.gpu, &EIGHT_BIT_FORMATS, ask)
        {
            warn!("{} cannot be driven: {error:#}", screen.output.name());
            return None;
        }
        Some(ten_bit)
    }

    fn committer(&self, crtc: &Crtc) -> Committer {
        Committer::new(
            Arc::clone(self.device.card()),
            crtc.handle,
            self.failed.clone(),
        )
    }

    fn disconnect(&mut self, index: usize) -> Output {
        let mut screen = self.screens.remove(index);
        // Its CRTC is let go of before the framebuffers it shows go.
        if self.session.is_active()
            && let Err(error) = screen.turn_off(&self.device)
        {
            warn!("{} did not turn off: {error}", screen.output.name());
        }
        for capture in screen.captures {
            capture.fail("the output is gone");
        }
        screen.output
    }

    pub(super) fn scan(&mut self) -> (Vec<Output>, Vec<Output>) {
        let mut objects = match self.device.objects() {
            Ok(objects) => objects,
            Err(error) => {
                warn!("cannot list the displays: {error}");
                return (Vec::new(), Vec::new());
            }
        };
        let mut unplugged = Vec::new();
        let mut index = 0;
        while index < self.screens.len() {
            let handle = self.screens[index].connector.handle;
            let connected = objects
                .connectors
                .iter()
                .any(|connector| connector.handle == handle && connector.connected);
            if connected {
                index += 1;
            } else {
                unplugged.push(self.disconnect(index));
            }
        }
        self.lend_out(&objects);
        for connector in &mut objects.connectors {
            if !connector.connected || connector.non_desktop() {
                continue;
            }
            let driven = self
                .screens
                .iter()
                .position(|screen| screen.connector.handle == connector.handle);
            let bad_link = connector.props.value("link-status") == Some(1);
            if driven.is_none() || bad_link || connector.modes.is_empty() {
                match self.device.probe_connector(connector.handle) {
                    Ok(probed) => connector.apply_probe(probed),
                    Err(error) => warn!("{} keeps the state last probed: {error}", connector.name),
                }
            }
            if let Some(screen_index) = driven {
                self.refresh_driven_screen(screen_index, connector, &objects.crtcs);
            }
        }
        let undriven: Vec<&Connector> = objects
            .connectors
            .iter()
            .filter(|connector| {
                connector.connected
                    && !connector.non_desktop()
                    && !self
                        .screens
                        .iter()
                        .any(|screen| screen.connector.handle == connector.handle)
            })
            .collect();
        let lent: Vec<crtc::Handle> = self
            .leases
            .given()
            .iter()
            .flat_map(|given| given.crtcs.iter().copied())
            .collect();
        let taken = self
            .screens
            .iter()
            .map(|screen| &screen.crtc)
            .chain(
                objects
                    .crtcs
                    .iter()
                    .filter(|crtc| lent.contains(&crtc.handle)),
            )
            .fold(0, |taken, crtc| taken | crtc.bit());
        let with_plane = objects
            .crtcs
            .iter()
            .filter(|crtc| self.primary_plane(&objects, crtc).is_some())
            .fold(0, |crtcs, crtc| crtcs | crtc.bit());
        let possible: Vec<u32> = undriven
            .iter()
            .map(|connector| connector.possible_crtcs & with_plane)
            .collect();
        let current: Vec<Option<usize>> = undriven
            .iter()
            .map(|connector| {
                let crtc = connector.crtc?;
                objects.crtcs.iter().position(|known| known.handle == crtc)
            })
            .collect();
        let mut plugged = Vec::new();
        for (connector, crtc) in kms::pair(&possible, &current, taken) {
            plugged.extend(self.connect(&objects, undriven[connector], &objects.crtcs[crtc]));
        }
        (plugged, unplugged)
    }

    fn lend_out(&mut self, objects: &Objects) {
        let gone: Vec<connector::Handle> = self
            .leases
            .given()
            .iter()
            .flat_map(|given| given.connectors.iter().copied())
            .filter(|handle| {
                !objects
                    .connectors
                    .iter()
                    .any(|connector| connector.handle == *handle && connector.connected)
            })
            .collect();
        self.leases.revoke(self.device.card(), &gone);
        let lendable: Vec<Lendable> = objects
            .connectors
            .iter()
            .filter(|connector| {
                self.session.is_active()
                    && connector.connected
                    && connector.non_desktop()
                    && !self
                        .leases
                        .given()
                        .iter()
                        .any(|given| given.connectors.contains(&connector.handle))
            })
            .map(|connector| Lendable {
                connector: connector.handle,
                name: connector.name.clone(),
                description: signal::display_info(&self.device, connector)
                    .and_then(|info| Some(format!("{} {}", info.make()?, info.model()?)))
                    .unwrap_or_else(|| connector.name.clone()),
            })
            .collect();
        self.leases.offer(&lendable);
    }

    fn refresh_driven_screen(&mut self, index: usize, connector: &Connector, crtcs: &[Crtc]) {
        let screen = &mut self.screens[index];
        let edid_changed =
            connector_edid_or_caps_changed(&screen.connector.props, &connector.props);
        screen.connector.props = connector.props.clone();
        if let Some(crtc) = crtcs.iter().find(|crtc| crtc.handle == screen.crtc.handle) {
            screen.crtc.props = crtc.props.clone();
        }
        if !connector.modes.is_empty() && connector.modes != screen.modes {
            screen.connector.modes.clone_from(&connector.modes);
            screen.modes.clone_from(&connector.modes);
            for &mode in &connector.modes {
                screen.output.add_mode(mode.into());
            }
        }
        if !edid_changed {
            return;
        }
        let edid_bytes = self.device.edid(&screen.connector);
        let info = edid_bytes
            .as_deref()
            .and_then(|bytes| Info::parse_edid(bytes).ok());
        screen.longest = longest_wait(info.as_ref());
        screen.primaries = info.as_ref().and_then(signal::display_primaries);
        let refreshed_hdr = screen
            .ten_bit
            .and(info.as_ref())
            .and_then(|parsed| signal::hdr_info(parsed, &screen.connector, &screen.crtc));
        screen.hdr = match (refreshed_hdr, screen.hdr.take()) {
            (Some(hdr_info), Some(prev)) => Some(ScreenHdr {
                info: hdr_info,
                ..prev
            }),
            (Some(hdr_info), None) => Some(ScreenHdr {
                info: hdr_info,
                peak: None,
                on: false,
                picture: 1.0,
            }),
            (None, _) => None,
        };
    }

    fn primary_plane(&self, objects: &Objects, crtc: &Crtc) -> Option<Plane> {
        objects
            .planes
            .iter()
            .find(|plane| {
                plane.kind == PlaneType::Primary
                    && plane.shows_on(crtc)
                    && !self
                        .screens
                        .iter()
                        .any(|screen| screen.plane.handle == plane.handle)
                    && !self
                        .leases
                        .given()
                        .iter()
                        .any(|given| given.planes.contains(&plane.handle))
            })
            .cloned()
    }

    pub(super) fn free_crtcs<'a>(&self, objects: &'a Objects) -> Vec<(&'a Crtc, plane::Handle)> {
        objects
            .crtcs
            .iter()
            .filter(|crtc| {
                !self
                    .screens
                    .iter()
                    .any(|screen| screen.crtc.handle == crtc.handle)
                    && !self
                        .leases
                        .given()
                        .iter()
                        .any(|given| given.crtcs.contains(&crtc.handle))
            })
            .filter_map(|crtc| Some((crtc, self.primary_plane(objects, crtc)?.handle)))
            .collect()
    }
}

fn cursor_plane(objects: &Objects, crtc: &Crtc, screens: &[Screen]) -> Option<Plane> {
    objects
        .planes
        .iter()
        .find(|plane| {
            plane.kind == PlaneType::Cursor
                && plane.shows_on(crtc)
                && !screens.iter().any(|screen| {
                    screen
                        .cursor
                        .as_ref()
                        .is_some_and(|cursor| cursor.plane.handle == plane.handle)
                })
        })
        .cloned()
}

fn overlay_plane(
    objects: &Objects,
    crtc: &Crtc,
    screen: &Screen,
    screens: &[Screen],
) -> Option<(Plane, AssignedZpos)> {
    let primary_zpos = Zpos::of(&screen.plane)?;
    let cursor_zpos = screen.cursor.as_ref().and_then(|c| Zpos::of(&c.plane));
    let index = screen.overlays.len() as u64;
    objects.planes.iter().find_map(|plane| {
        if plane.kind != PlaneType::Overlay || !plane.shows_on(crtc) {
            return None;
        }
        let taken = screens.iter().any(|seen| {
            seen.overlays
                .iter()
                .any(|overlay| overlay.plane.handle == plane.handle)
        });
        if taken {
            return None;
        }
        let zpos = choose_zpos(Zpos::of(plane)?, primary_zpos, cursor_zpos, index)?;
        Some((plane.clone(), zpos))
    })
}

pub(super) fn gpu_path(seat: &str) -> anyhow::Result<PathBuf> {
    let cards = seat_cards(seat).context("looking for the seat's GPUs")?;
    let boots = |card: &udev::Device| {
        card.parent_with_subsystem("pci")
            .ok()
            .flatten()
            .and_then(|pci| pci.attribute_value("boot_vga").map(|boot| boot == "1"))
            .unwrap_or(false)
    };
    if let Some(path) = cards
        .iter()
        .filter(|card| boots(card))
        .find_map(udev::Device::devnode)
    {
        return Ok(path.to_owned());
    }
    let mut paths: Vec<PathBuf> = cards
        .iter()
        .filter_map(|card| card.devnode().map(Path::to_owned))
        .collect();
    paths.sort();
    let primary = |path: &&PathBuf| {
        DrmNode::from_path(path)
            .ok()
            .filter(|node| node.ty() == NodeType::Primary)
    };
    paths
        .iter()
        .filter_map(|path| Some((path, primary(&path)?)))
        .find(|(_, node)| {
            node.node_with_type(NodeType::Render)
                .is_some_and(|render| render.is_ok())
        })
        .map(|(path, _)| path)
        .or_else(|| paths.iter().find(|path| primary(path).is_some()))
        .cloned()
        .ok_or_else(|| anyhow!("the seat {seat} has no GPU"))
}

fn seat_cards(seat: &str) -> std::io::Result<Vec<udev::Device>> {
    let mut enumerator = udev::Enumerator::new()?;
    enumerator.match_subsystem("drm")?;
    enumerator.match_sysname("card[0-9]*")?;
    Ok(enumerator
        .scan_devices()?
        .filter(|card| {
            card.property_value("ID_SEAT")
                .map_or(seat == "seat0", |id| id == seat)
        })
        .collect())
}

/// One period at the display's lowest VRR rate from its EDID plus 2 Hz of
/// margin, at most 1/30 s.
fn longest_wait(info: Option<&Info>) -> Duration {
    let lowest = info.and_then(|info| {
        info.edid()?
            .display_descriptors()
            .iter()
            .find_map(libdisplay_info::edid::DisplayDescriptorRef::range_limits)
            .map(|limits| limits.min_vert_rate_hz)
    });
    let hertz = lowest
        .filter(|&hertz| hertz > 0)
        .map_or(30, |hertz| (hertz + 2).max(30));
    Duration::from_secs(1) / hertz.cast_unsigned()
}

pub(super) fn connector_edid_or_caps_changed(before: &kms::Props, after: &kms::Props) -> bool {
    ["EDID", "vrr_capable", "Colorspace", "HDR_OUTPUT_METADATA"]
        .iter()
        .any(|name| before.value(name) != after.value(name))
}

fn takes_ten_bits(info: &Info, edid_bytes: &[u8]) -> bool {
    let hdr = info.hdr_static_metadata();
    if hdr.pq || hdr.hlg {
        return true;
    }
    if let Some(edid) = info.edid() {
        if edid
            .video_input_digital()
            .and_then(|input| input.color_bit_depth)
            .is_some_and(|bits| bits >= 10)
        {
            return true;
        }
        if edid_extensions_take_ten_bits(&edid) {
            return true;
        }
    }
    cta_deep_color(edid_bytes)
}

fn edid_extensions_take_ten_bits(edid: &libdisplay_info::edid::Edid<'_>) -> bool {
    for extension in edid.extensions() {
        if let Some(display_id) = libdisplay_info::displayid::DisplayId::from_extension(extension)
            && display_id.data_blocks().iter().any(|block| {
                block.display_params().is_some_and(|params| {
                    params.bits_per_color_overall >= 10 || params.bits_per_color_native >= 10
                })
            })
        {
            return true;
        }
        if let Some(cta) = libdisplay_info::cta::CTA::from_extension(extension)
            && cta.data_blocks().iter().any(|block| {
                block.vesa_dddb().is_some_and(|dddb| {
                    dddb.bit_depth_interface >= 10 || dddb.bit_depth_display >= 10
                })
            })
        {
            return true;
        }
    }
    false
}

fn cta_deep_color(edid_bytes: &[u8]) -> bool {
    for block in edid_bytes.as_chunks::<128>().0.iter().skip(1) {
        if block[0] != 0x02 || block[1] < 3 {
            continue;
        }
        let dtd_offset = usize::from(block[2]);
        if !(4..=127).contains(&dtd_offset) {
            continue;
        }
        if cta_data_blocks_have_deep_color(&block[4..dtd_offset]) {
            return true;
        }
    }
    false
}

fn cta_data_blocks_have_deep_color(mut collection: &[u8]) -> bool {
    while let Some((&header, rest)) = collection.split_first() {
        let tag = header >> 5;
        let len = usize::from(header & 0x1F);
        let Some((payload, tail)) = rest.split_at_checked(len) else {
            break;
        };
        collection = tail;
        if cta_block_has_deep_color(tag, payload) {
            return true;
        }
    }
    false
}

fn cta_block_has_deep_color(tag: u8, payload: &[u8]) -> bool {
    // HDMI 1.4b VSDB (IEEE OUI 0x000C03): byte 6 bits 4..=6 carry DC_30/36/48bit.
    if tag == 3 && payload.starts_with(&[0x03, 0x0C, 0x00]) {
        return payload.get(5).is_some_and(|&flags| flags & 0x70 != 0);
    }
    // HDMI Forum HF-VSDB (OUI 0xC45DD8) and HF-SCDB (extended tag 0x79) share
    // the Sink Capability Data Structure layout starting at payload[3..].
    let is_hf_vsdb = tag == 3 && payload.starts_with(&[0xD8, 0x5D, 0xC4]);
    let is_hf_scdb = tag == 7 && payload.first() == Some(&0x79);
    if !(is_hf_vsdb || is_hf_scdb) {
        return false;
    }
    let Some(scds) = payload.get(3..) else {
        return false;
    };
    let dc_420 = scds.get(3).is_some_and(|&flags| flags & 0x07 != 0);
    let dsc_deep = scds
        .get(7)
        .is_some_and(|&flags| flags & 0x80 != 0 && flags & 0x07 != 0);
    dc_420 || dsc_deep
}

#[cfg(test)]
mod tests {
    use libdisplay_info::info::Info;

    use super::{connector_edid_or_caps_changed, takes_ten_bits};

    fn edid_13_with_cta(blocks: &[u8]) -> Vec<u8> {
        let mut edid = vec![0_u8; 256];
        edid[0..8].copy_from_slice(&[0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00]);
        edid[8..10].copy_from_slice(&[0x52, 0x74]);
        edid[18..20].copy_from_slice(&[0x01, 0x03]);
        edid[20] = 0x80;
        edid[126] = 1;
        edid[127] = 0_u8.wrapping_sub(edid[..127].iter().copied().fold(0_u8, u8::wrapping_add));

        let cta = &mut edid[128..256];
        cta[0..4].copy_from_slice(&[0x02, 0x03, (4 + blocks.len()) as u8, 0x00]);
        cta[4..4 + blocks.len()].copy_from_slice(blocks);
        cta[127] = 0_u8.wrapping_sub(cta[..127].iter().copied().fold(0_u8, u8::wrapping_add));
        edid
    }

    fn edid_14_with_depth(depth_bits: u8) -> Vec<u8> {
        let mut edid = vec![0_u8; 128];
        edid[0..8].copy_from_slice(&[0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00]);
        edid[8..10].copy_from_slice(&[0x52, 0x74]);
        edid[18..20].copy_from_slice(&[0x01, 0x04]);
        edid[20] = 0x80 | (depth_bits << 4);
        edid[127] = 0_u8.wrapping_sub(edid[..127].iter().copied().fold(0_u8, u8::wrapping_add));
        edid
    }

    fn edid_13_with_displayid_10bit() -> Vec<u8> {
        let mut edid = vec![0_u8; 256];
        edid[0..8].copy_from_slice(&[0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00]);
        edid[8..10].copy_from_slice(&[0x52, 0x74]);
        edid[18..20].copy_from_slice(&[0x01, 0x03]);
        edid[20] = 0x80;
        edid[126] = 1;
        edid[127] = 0_u8.wrapping_sub(edid[..127].iter().copied().fold(0_u8, u8::wrapping_add));

        let ext = &mut edid[128..256];
        let body = [
            0x01, 0x00, 12, 0x58, 0x02, 0x54, 0x01, 0x00, 0x0A, 0xA0, 0x05, 0x00, 120, 78, 0x79,
        ];
        ext[0] = 0x70;
        ext[1] = 0x13;
        ext[2] = body.len() as u8;
        ext[3] = 0x03;
        ext[4] = 0x00;
        ext[5..5 + body.len()].copy_from_slice(&body);
        ext[5 + body.len()] = 0_u8.wrapping_sub(
            ext[1..5 + body.len()]
                .iter()
                .copied()
                .fold(0_u8, u8::wrapping_add),
        );
        ext[127] = 0_u8.wrapping_sub(ext[..127].iter().copied().fold(0_u8, u8::wrapping_add));
        edid
    }

    #[test]
    fn takes_ten_bits_detects_vsdb_hf_vsdb_hf_scdb_displayid_and_hdr_pq() {
        let sdr_8bit = edid_14_with_depth(2);
        let parsed = Info::parse_edid(&sdr_8bit).expect("8-bit EDID");
        assert!(!takes_ten_bits(&parsed, &sdr_8bit));

        let base_10bit = edid_14_with_depth(3);
        let parsed = Info::parse_edid(&base_10bit).expect("10-bit EDID");
        assert!(takes_ten_bits(&parsed, &base_10bit));

        let sdr_13 = edid_13_with_cta(&[]);
        let parsed = Info::parse_edid(&sdr_13).expect("EDID 1.3");
        assert!(!takes_ten_bits(&parsed, &sdr_13));

        // HDMI 1.4b VSDB with DC_30bit.
        let hdmi_vsdb = edid_13_with_cta(&[0x66, 0x03, 0x0C, 0x00, 0x10, 0x00, 0x10]);
        let parsed = Info::parse_edid(&hdmi_vsdb).expect("HDMI VSDB EDID");
        assert!(takes_ten_bits(&parsed, &hdmi_vsdb));

        // HDMI Forum HF-VSDB with DC_30bit_420.
        let hf_vsdb = edid_13_with_cta(&[0x67, 0xD8, 0x5D, 0xC4, 0x01, 0x00, 0x00, 0x01]);
        let parsed = Info::parse_edid(&hf_vsdb).expect("HF-VSDB EDID");
        assert!(takes_ten_bits(&parsed, &hf_vsdb));

        // HDMI Forum HF-VSDB with DSC 1.2 + 10 bpc.
        let hf_vsdb_dsc = edid_13_with_cta(&[
            0x6D, 0xD8, 0x5D, 0xC4, 0x01, 0x00, 0x00, 0x10, 0x00, 0x00, 0x00, 0x81, 0x11, 0x00,
        ]);
        let parsed = Info::parse_edid(&hf_vsdb_dsc).expect("HF-VSDB DSC EDID");
        assert!(takes_ten_bits(&parsed, &hf_vsdb_dsc));

        // HDMI Forum HF-SCDB with DC_30bit_420.
        let hf_scdb = edid_13_with_cta(&[0xE8, 0x79, 0x00, 0x00, 0x01, 0x00, 0x00, 0x01, 0x00]);
        let parsed = Info::parse_edid(&hf_scdb).expect("HF-SCDB EDID");
        assert!(takes_ten_bits(&parsed, &hf_scdb));

        // CTA-861 HDR Static Metadata with PQ on an EDID 1.3 base block.
        let hdr_pq = edid_13_with_cta(&[0xE6, 0x06, 0x05, 0x01, 100, 96, 10]);
        let parsed = Info::parse_edid(&hdr_pq).expect("HDR PQ EDID");
        assert!(takes_ten_bits(&parsed, &hdr_pq));

        // DisplayID 1.3 Display Parameters reporting 10-bit native color depth.
        let displayid = edid_13_with_displayid_10bit();
        let parsed = Info::parse_edid(&displayid).expect("DisplayID EDID");
        assert!(takes_ten_bits(&parsed, &displayid));
    }

    #[test]
    fn driven_connector_detects_edid_and_vrr_capability_changes() {
        use meridian_kms::{
            Prop, Props,
            drm::control::{from_u32, property},
        };

        let make = |edid: u64, vrr: u64| {
            Props::from(vec![
                Prop {
                    name: "EDID".to_owned(),
                    handle: from_u32(1).expect("prop handle"),
                    value: edid,
                    kind: property::ValueType::Blob,
                    mutable: false,
                },
                Prop {
                    name: "vrr_capable".to_owned(),
                    handle: from_u32(2).expect("prop handle"),
                    value: vrr,
                    kind: property::ValueType::UnsignedRange(0, 1),
                    mutable: false,
                },
            ])
        };
        assert!(!connector_edid_or_caps_changed(&make(10, 0), &make(10, 0)));
        assert!(connector_edid_or_caps_changed(&make(10, 0), &make(11, 0)));
        assert!(connector_edid_or_caps_changed(&make(10, 0), &make(10, 1)));
    }
}
