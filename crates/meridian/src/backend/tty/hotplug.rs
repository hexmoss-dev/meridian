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
        control::{Mode as DrmMode, ModeTypeFlags, PlaneType, connector, crtc, plane},
        node::{DrmNode, NodeType},
    },
};
use tracing::{info, warn};

use super::super::signal;
use super::{
    EIGHT_BIT_FORMATS, TEN_BIT_FORMATS, Tty,
    color::{ColorState, adopt, connect_ten_bit_bpc_range, reapply_color_state, with_ten_bit_bpc},
    committer::Committer,
    lease::Lendable,
    overlay::{AssignedZpos, Overlay, Zpos, choose_zpos},
    screen::{Screen, ScreenHdr},
};
use crate::{
    geometry::Transform,
    outputs::{Mode, Output, PhysicalProperties},
};

#[derive(Debug, Default)]
pub(super) struct ScanOutcome {
    pub plugged: Vec<Output>,
    pub unplugged: Vec<Output>,
    pub driven_changed: bool,
    pub needs_frame: bool,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct DrivenRefresh {
    changed: bool,
    needs_frame: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct DrivenRefreshPlan {
    pub preferred: Option<DrmMode>,
    pub fallback_mode: Option<DrmMode>,
    pub force_modeset: bool,
    pub rebuild_swapchain: bool,
}

pub(super) fn driven_refresh_plan(
    configured: DrmMode,
    modes: &[DrmMode],
    bad_link: bool,
) -> DrivenRefreshPlan {
    let preferred = modes
        .iter()
        .find(|mode| mode.mode_type().contains(ModeTypeFlags::PREFERRED))
        .or_else(|| modes.first())
        .copied();
    let configured_present = modes.is_empty() || modes.contains(&configured);
    let fallback_mode = (!configured_present).then_some(preferred).flatten();
    let force_modeset = bad_link || fallback_mode.is_some();
    let rebuild_swapchain = fallback_mode.is_some();
    DrivenRefreshPlan {
        preferred,
        fallback_mode,
        force_modeset,
        rebuild_swapchain,
    }
}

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
        self.drain_retiring_matching(|screen| screen.plane.handle == plane.handle);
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
        let output = Output::new(
            name,
            physical_properties(info.as_ref(), connector.size, connector.subpixel.into()),
        );
        for &mode in modes {
            output.add_mode(mode.into());
        }
        output.set_preferred(preferred.into());
        let transform = panel_transform(connector.panel_orientation());
        output.change_current_state(Some(initial.into()), Some(transform), None, None);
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
        self.attach_screen_planes(objects, crtc, &mut screen);
        adopt(&mut screen, self.sdr_white, self.warmth);
        self.screens.push(screen);
        Some(output)
    }

    fn attach_screen_planes(&mut self, objects: &Objects, crtc: &Crtc, screen: &mut Screen) {
        if let Some(plane) = cursor_plane(objects, crtc, &self.screens, &self.retiring_screens) {
            screen.take_cursor_plane(&self.device, &mut self.gpu, plane);
        }
        // One each, for every display to have one where the card has few.
        if let Some((plane, zpos)) =
            overlay_plane(objects, crtc, screen, &self.screens, &self.retiring_screens)
        {
            screen.overlays.push(Overlay::new(plane, zpos));
        }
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
            self.commit_events.clone(),
        )
    }

    fn drain_retiring_matching(&mut self, matches: impl Fn(&Screen) -> bool) {
        drain_retiring_matching(
            &mut self.retiring_screens,
            matches,
            Screen::wait_for_commits,
        );
    }

    fn disconnect(&mut self, index: usize) -> Output {
        let mut screen = self.screens.remove(index);
        for capture in screen.captures.drain(..) {
            capture.fail("the output is gone");
        }
        let output = screen.output.clone();
        // Keep the retiring screen alive until its asynchronous turn-off commit
        // finishes so KMS framebuffers drop after CRTC detach without blocking
        // the main thread on `Committer::drop`'s `thread.join()`.
        if self.session.is_active() {
            match screen.turn_off() {
                Ok(serial) => self.retiring_screens.push((screen, serial)),
                Err(error) => warn!("{} did not turn off: {error}", output.name()),
            }
        }
        output
    }

    pub(super) fn scan(&mut self) -> ScanOutcome {
        let mut objects = match self.device.objects() {
            Ok(objects) => objects,
            Err(error) => {
                warn!("cannot list the displays: {error}");
                return ScanOutcome::default();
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
        let driven = self.probe_connectors(&mut objects);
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
            let target_crtc = &objects.crtcs[crtc];
            self.drain_retiring_matching(|screen| screen.crtc.handle == target_crtc.handle);
            plugged.extend(self.connect(&objects, undriven[connector], target_crtc));
        }
        ScanOutcome {
            plugged,
            unplugged,
            driven_changed: driven.changed,
            needs_frame: driven.needs_frame,
        }
    }

    fn probe_connectors(&mut self, objects: &mut Objects) -> DrivenRefresh {
        let mut combined = DrivenRefresh::default();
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
                let refresh =
                    self.refresh_driven_screen(screen_index, connector, &objects.crtcs, bad_link);
                combined.changed |= refresh.changed;
                combined.needs_frame |= refresh.needs_frame;
            }
        }
        combined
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

    fn refresh_driven_screen(
        &mut self,
        index: usize,
        connector: &Connector,
        crtcs: &[Crtc],
        pre_bad_link: bool,
    ) -> DrivenRefresh {
        let screen = &mut self.screens[index];
        let bad_link = pre_bad_link || connector.props.value("link-status") == Some(1);
        let edid_changed =
            connector_edid_or_caps_changed(&screen.connector.props, &connector.props);
        screen.connector.props = connector.props.clone();
        if let Some(crtc) = crtcs.iter().find(|crtc| crtc.handle == screen.crtc.handle) {
            screen.crtc.props = crtc.props.clone();
        }
        let modes_changed = !connector.modes.is_empty() && connector.modes != screen.modes;
        let plan = driven_refresh_plan(
            screen.refresh_policy.configured(),
            &connector.modes,
            bad_link,
        );
        if modes_changed {
            screen.connector.modes.clone_from(&connector.modes);
            screen.modes.clone_from(&connector.modes);
            let modes: Vec<Mode> = connector.modes.iter().copied().map(Mode::from).collect();
            screen
                .output
                .replace_modes(&modes, plan.preferred.map(Mode::from));
        }
        if let Some(fallback) = plan.fallback_mode {
            screen.refresh_policy.set_configured(fallback);
            screen.wanted.mode = Some(fallback);
            screen
                .output
                .change_current_state(Some(fallback.into()), None, None, None);
        }
        if plan.rebuild_swapchain {
            screen.drop_swapchain();
        }
        if plan.force_modeset {
            screen.taken_back();
        }
        if edid_changed {
            self.refresh_driven_edid(index);
        }
        DrivenRefresh {
            changed: modes_changed || edid_changed || plan.fallback_mode.is_some(),
            needs_frame: plan.force_modeset || edid_changed,
        }
    }

    fn refresh_driven_edid(&mut self, index: usize) {
        let screen = &mut self.screens[index];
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
        let signalled = signal::signalled(&screen.connector);
        let (hdr_changed, forget) = apply_edid_hdr(
            &mut ColorState {
                ten_bit: screen.ten_bit,
                hdr: &mut screen.hdr,
                target: &mut screen.target,
                wanted: &mut screen.wanted,
                crtc: &screen.crtc,
                gamma: screen.gamma.as_ref(),
            },
            refreshed_hdr,
            signalled,
            self.sdr_white,
            self.warmth,
            |on| signal::colorspace(&screen.connector, on),
        );
        if forget {
            screen.forget_contents();
        }
        if hdr_changed {
            self.hdr_changed = true;
            self.wake();
        }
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
                        .retiring_screens
                        .iter()
                        .any(|(screen, _)| screen.crtc.handle == crtc.handle)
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

pub(super) fn complete_retiring<T>(
    retiring: &mut Vec<(T, u64)>,
    crtc: crtc::Handle,
    serial: u64,
    crtc_of: impl Fn(&T) -> crtc::Handle,
) -> Option<T> {
    let index = retiring
        .iter()
        .position(|(screen, expected)| crtc_of(screen) == crtc && *expected == serial)?;
    Some(retiring.swap_remove(index).0)
}

pub(super) fn drain_retiring_matching<T>(
    retiring: &mut Vec<(T, u64)>,
    matches: impl Fn(&T) -> bool,
    mut wait: impl FnMut(&T),
) {
    let mut index = 0;
    while index < retiring.len() {
        if matches(&retiring[index].0) {
            let (screen, _) = retiring.swap_remove(index);
            wait(&screen);
            drop(screen);
        } else {
            index += 1;
        }
    }
}

fn apply_edid_hdr(
    screen: &mut ColorState<'_>,
    refreshed_hdr: Option<signal::HdrInfo>,
    signalled: bool,
    sdr_white: f64,
    warmth: f64,
    colorspace: impl FnOnce(bool) -> Option<u64>,
) -> (bool, bool) {
    let was_hdr_on = screen.hdr.as_ref().is_some_and(|hdr| hdr.on);
    let had_hdr = screen.hdr.is_some();
    *screen.hdr = match (refreshed_hdr, screen.hdr.take()) {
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
    let now_hdr_on = screen.hdr.as_ref().is_some_and(|hdr| hdr.on);
    if was_hdr_on || now_hdr_on {
        let target_changed = reapply_color_state(screen, signalled, sdr_white, warmth, colorspace);
        (true, target_changed || (was_hdr_on && !now_hdr_on))
    } else {
        (had_hdr != screen.hdr.is_some(), false)
    }
}

fn cursor_plane(
    objects: &Objects,
    crtc: &Crtc,
    screens: &[Screen],
    retiring: &[(Screen, u64)],
) -> Option<Plane> {
    objects
        .planes
        .iter()
        .find(|plane| {
            plane.kind == PlaneType::Cursor
                && plane.shows_on(crtc)
                && !screens
                    .iter()
                    .chain(retiring.iter().map(|(screen, _)| screen))
                    .any(|screen| {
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
    retiring: &[(Screen, u64)],
) -> Option<(Plane, AssignedZpos)> {
    let primary_zpos = Zpos::of(&screen.plane)?;
    let cursor_zpos = screen.cursor.as_ref().and_then(|c| Zpos::of(&c.plane));
    let index = screen.overlays.len() as u64;
    objects.planes.iter().find_map(|plane| {
        if plane.kind != PlaneType::Overlay || !plane.shows_on(crtc) {
            return None;
        }
        let taken = screens
            .iter()
            .chain(retiring.iter().map(|(seen, _)| seen))
            .any(|seen| {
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

pub(super) fn physical_properties(
    info: Option<&Info>,
    size: Option<(u32, u32)>,
    subpixel: crate::outputs::Subpixel,
) -> PhysicalProperties {
    let (make, product, serial) = info
        .map(|info| (info.make(), info.model(), info.serial()))
        .unwrap_or_default();
    let named = |text: Option<String>| text.unwrap_or_else(|| "Unknown".to_owned());
    let (width, height) = size.unwrap_or((0, 0));
    PhysicalProperties {
        size: (width.cast_signed(), height.cast_signed()).into(),
        subpixel,
        make: named(make),
        model: named(product),
        serial_number: serial.unwrap_or_default(),
    }
}

pub(super) fn panel_transform(orientation: kms::PanelOrientation) -> Transform {
    match orientation {
        kms::PanelOrientation::Normal => Transform::Normal,
        kms::PanelOrientation::UpsideDown => Transform::_180,
        kms::PanelOrientation::LeftSideUp => Transform::_90,
        kms::PanelOrientation::RightSideUp => Transform::_270,
    }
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
mod tests;
