//! Glass: what is behind a surface's glass is drawn again on its own, as
//! far out as the blur reaches, blurred, and shown under the surface cut to
//! each shape it asked for. The overview's blurred wallpaper goes through
//! the same blur.

pub(super) use meridian_renderer::glass::chain;
use meridian_renderer::glass::{SLACK, backdrop, gauge, grown, pane, reach, thinned};

use std::{
    collections::VecDeque,
    rc::Rc,
    time::{Duration, Instant},
};

use foldhash::HashMap;

use meridian_kms::drm::buffer::DrmFourcc;
use meridian_vulkan::{Renderer, Texture, VulkanError};
use wayland_server::{Resource, protocol::wl_surface::WlSurface};

pub use self::pane::{Contrast, Placed, Shape};
use self::{
    backdrop::Backdrop,
    chain::Chain,
    gauge::{Gauge, Measure},
    pane::{Bend, Optics, Pane, pane_params},
};
use super::{OutputElement, Place, target::Target};
use crate::{
    canvas::with_canvas,
    color::NamedPrimaries,
    compositor::with_states,
    geometry::{Logical, Physical, Point, Rectangle, Scale, Size, Transform},
    glass::{CardGlass, Glass, glass_of},
    outputs::Output,
    renderer::{
        self,
        programs::{box_shadow, glass, rounded_rect, rounded_texture},
    },
    scene::{self, Content, Draw, History, Id, Sampled, View},
};

const SPARE_FOR: Duration = Duration::from_secs(30);
pub(super) const WALLPAPER_FROST: u32 = 5;
// Pixel slack around a sibling glass pane's extent to accept its own
// anti-aliased border, stroke, or icon glyph painted on top of it.
const SIBLING_GLYPH_SLACK: i32 = 2;
// Upper physical thickness for a 1 logical px header divider up to 4x scale.
const BAND_HAIRLINE_MAX_PX: i32 = 4;
// Maximum compatible intra-window panes considered in one pairwise
// coalescing group, keeping worst-case clustering work bounded.
const MAX_CLUSTER_CANDIDATES: usize = 32;
// Maximum `elements` span scanned between the topmost and bottommost
// pane of a coalesced cluster.
const MAX_CLUSTER_ELEMENT_SPAN: usize = 512;

/// What an output keeps of the glass on it from frame to frame, by the
/// element of the surface it is under.
#[derive(Debug, Default)]
pub struct Panes {
    surfaces: HashMap<Id, Glazed>,
    slots: HashMap<Id, PaneSlots>,
    spare: Option<(Backdrop, Instant)>,
    /// What is behind each canvas measured, by the canvas' floor.
    gauges: HashMap<Id, Gauge>,
    tints: HashMap<Id, Gauge>,
}

impl Panes {
    /// When a gauge wants a frame, to read or to take up its reading.
    pub fn gauge_due(&self) -> Option<Instant> {
        self.gauges
            .values()
            .chain(self.tints.values())
            .filter_map(Gauge::due)
            .min()
    }

    /// When the backdrop of glass gone is let go of, if one is kept.
    pub fn spare_until(&self) -> Option<Instant> {
        self.spare.as_ref().map(|(_, since)| *since + SPARE_FOR)
    }

    /// Lets go of the backdrop of glass gone once it was kept its while.
    pub fn let_go_of_spare(&mut self, now: Instant) {
        self.spare
            .take_if(|(_, since)| now.saturating_duration_since(*since) >= SPARE_FOR);
    }

    pub fn let_go_of_spare_at_once(&mut self) {
        self.spare = None;
    }

    /// Drops all cached glass backdrops, gauges, and tints.
    pub fn clear(&mut self) {
        self.surfaces.clear();
        self.slots.clear();
        self.spare = None;
        self.gauges.clear();
        self.tints.clear();
    }

    fn keep(&mut self, backdrop: Backdrop, now: Instant) {
        if self
            .spare
            .as_ref()
            .is_none_or(|(spare, _)| pixels(spare.area) <= pixels(backdrop.area))
        {
            self.spare = Some((backdrop, now));
        }
    }

    fn fit(
        &mut self,
        renderer: &mut Renderer,
        key: Id,
        needed: Rectangle<i32, Physical>,
        whole: Rectangle<i32, Physical>,
        blur: (u32, f32),
        fourcc: DrmFourcc,
    ) -> Result<(), VulkanError> {
        let kept = self
            .surfaces
            .get_mut(&key)
            .map(|glazed| &mut glazed.backdrop)
            .filter(|backdrop| matches_backdrop(backdrop, blur, fourcc));
        if let Some(backdrop) = kept {
            if backdrop.area.contains_rect(needed) && whole.contains_rect(backdrop.area) {
                return Ok(());
            }
            // Glass moving, as a window's does on its way into the
            // overview, takes its backdrop along while it has slack on
            // each overflowing axis and stays locked to the blur grid.
            if has_move_slack(backdrop.area, needed, whole, blur.0)
                && let Some(area) = moved_over(backdrop.area.size, needed, whole, blur.0)
            {
                backdrop.move_to(area);
                return Ok(());
            }
        }
        let outgrew = self.surfaces.get(&key).is_some_and(|glazed| {
            matches_backdrop(&glazed.backdrop, blur, fourcc)
                && !glazed.backdrop.area.contains_rect(needed)
        });
        let backdrop = if let Some(backdrop) = self.spare_for(needed, whole, blur, fourcc) {
            backdrop
        } else {
            Backdrop::with_format(
                renderer,
                backdrop_area(needed, whole, blur.0, outgrew),
                blur,
                fourcc,
            )?
        };
        let glazed = Glazed {
            id: Id::new(),
            backdrop,
        };
        if let Some(outgrown) = self.surfaces.insert(key, glazed) {
            self.keep(outgrown.backdrop, Instant::now());
        }
        Ok(())
    }

    fn spare_for(
        &mut self,
        needed: Rectangle<i32, Physical>,
        whole: Rectangle<i32, Physical>,
        blur: (u32, f32),
        fourcc: DrmFourcc,
    ) -> Option<Backdrop> {
        let (backdrop, _) = self.spare.take_if(|(spare, _)| {
            matches_backdrop(spare, blur, fourcc)
                && spare.area.contains_rect(needed)
                && whole.contains_rect(spare.area)
                && pixels(spare.area) <= 2 * pixels(needed)
        })?;
        Some(backdrop)
    }
}

fn matches_backdrop(backdrop: &Backdrop, blur: (u32, f32), fourcc: DrmFourcc) -> bool {
    (backdrop.halvings, backdrop.spread) == blur
        && backdrop.behind().0.format().fourcc == fourcc as u32
}

fn blur_unit(halvings: u32) -> i32 {
    1_i32 << halvings.min(16)
}

fn has_move_slack(
    area: Rectangle<i32, Physical>,
    needed: Rectangle<i32, Physical>,
    whole: Rectangle<i32, Physical>,
    halvings: u32,
) -> bool {
    let unit = blur_unit(halvings);
    let axis_ready = |start: i32, size: i32, req_start: i32, req_size: i32, room: i32| {
        let fits = req_start >= start && req_start + req_size <= start + size;
        fits || size >= req_size + 2 * unit || size + unit > room
    };
    axis_ready(
        area.loc.x,
        area.size.w,
        needed.loc.x,
        needed.size.w,
        whole.size.w,
    ) && axis_ready(
        area.loc.y,
        area.size.h,
        needed.loc.y,
        needed.size.h,
        whole.size.h,
    )
}

fn aligned_span(start: i32, size: i32, low: i32, length: i32, unit: i32) -> (i32, i32) {
    let clamped_start = start.clamp(low, low + length);
    let clamped_end = (start + size).clamp(clamped_start, low + length);
    let aligned_start = low + ((clamped_start - low) / unit) * unit;
    let wanted = (((clamped_end - aligned_start + unit - 1) / unit) * unit).min(length);
    (aligned_start.min(low + length - wanted), wanted)
}

fn backdrop_area(
    needed: Rectangle<i32, Physical>,
    whole: Rectangle<i32, Physical>,
    halvings: u32,
    outgrew: bool,
) -> Rectangle<i32, Physical> {
    let (across, down) = if outgrew {
        (
            (needed.size.w / 8).max(SLACK),
            (needed.size.h / 8).max(SLACK),
        )
    } else {
        (0, 0)
    };
    let room = Rectangle::new(
        (needed.loc.x - across, needed.loc.y - down).into(),
        (needed.size.w + 2 * across, needed.size.h + 2 * down).into(),
    );
    let area = room.intersection(whole).unwrap_or(needed);
    let unit = blur_unit(halvings);
    let (x, w) = aligned_span(area.loc.x, area.size.w, whole.loc.x, whole.size.w, unit);
    let (y, h) = aligned_span(area.loc.y, area.size.h, whole.loc.y, whole.size.h, unit);
    Rectangle::new((x, y).into(), (w, h).into())
}

fn moved_axis(start: i32, length: i32, wanted: i32, low: i32, room: i32, unit: i32) -> Option<i32> {
    let min_pos = low.max(start + length - wanted);
    let max_pos = start.min(low + room - wanted);
    if min_pos > max_pos {
        return None;
    }
    let ideal = (start - (wanted - length) / 2).clamp(min_pos, max_pos);
    let grid_min = low + ((min_pos - low + unit - 1) / unit) * unit;
    let grid_max = low + ((max_pos - low) / unit) * unit;
    if grid_min <= grid_max {
        let rounded = low + ((ideal - low + unit / 2) / unit) * unit;
        return Some(rounded.clamp(grid_min, grid_max));
    }
    (wanted + unit > room).then_some(ideal)
}

fn moved_over(
    size: Size<i32, Physical>,
    needed: Rectangle<i32, Physical>,
    whole: Rectangle<i32, Physical>,
    halvings: u32,
) -> Option<Rectangle<i32, Physical>> {
    if size.w < needed.size.w
        || size.h < needed.size.h
        || size.w > whole.size.w
        || size.h > whole.size.h
    {
        return None;
    }
    let unit = blur_unit(halvings);
    let x = moved_axis(
        needed.loc.x,
        needed.size.w,
        size.w,
        whole.loc.x,
        whole.size.w,
        unit,
    )?;
    let y = moved_axis(
        needed.loc.y,
        needed.size.h,
        size.h,
        whole.loc.y,
        whole.size.h,
        unit,
    )?;
    let area = Rectangle::new((x, y).into(), size);
    area.contains_rect(needed).then_some(area)
}

fn pixels(area: Rectangle<i32, Physical>) -> i64 {
    i64::from(area.size.w) * i64::from(area.size.h)
}

#[derive(Debug)]
struct Glazed {
    id: Id,
    backdrop: Backdrop,
}

#[derive(Debug, Default)]
struct PaneSlots {
    ids: Vec<Id>,
    insides: Vec<Id>,
    behinds: Vec<Id>,
    baked: Vec<Option<BakedPane>>,
}

#[derive(Debug)]
struct BakedPane {
    key: BakeKey,
    texture: Texture,
    history: Rc<History>,
    opaque: Vec<Rectangle<i32, Physical>>,
}

#[derive(Debug, Clone, Copy)]
struct WindowClip {
    clip: Option<(Rectangle<f64, Physical>, [f64; 4])>,
    normalize_alpha: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BakeKey {
    area: Rectangle<i32, Physical>,
    backdrop_id: Id,
    backdrop_area: Rectangle<i32, Physical>,
    blur_count: u64,
    behind_count: u64,
    fourcc: u32,
    rect: [u64; 4],
    radii: [u64; 4],
    opacity: u32,
    fade: u64,
    scale: u64,
    at_edge: [bool; 4],
    contrast: Contrast,
    clarity: u32,
    refraction: u32,
    bend: Bend,
    white: u32,
    rimmed: bool,
    lens: bool,
    clip: Option<([u64; 4], [u64; 4])>,
    normalize_alpha: bool,
    bt2020: bool,
    simple_corners: bool,
}

impl BakeKey {
    #[expect(
        clippy::too_many_arguments,
        reason = "captures every parameter that determines a baked 1x glass pane texture"
    )]
    fn of(
        area: Rectangle<i32, Physical>,
        (backdrop_id, backdrop_area, blur_count, behind_count): (
            Id,
            Rectangle<i32, Physical>,
            u64,
            u64,
        ),
        fourcc: DrmFourcc,
        shape: &Placed,
        glass: &Glass,
        (optics, refraction, rimmed): (Optics, f32, bool),
        window_clip: WindowClip,
        target: &Target,
        simple_corners: bool,
    ) -> Self {
        let bt2020 = target.description.named == Some(NamedPrimaries::Bt2020)
            || target.description.primaries == NamedPrimaries::Bt2020.primaries();
        Self {
            area,
            backdrop_id,
            backdrop_area,
            blur_count,
            behind_count,
            fourcc: fourcc as u32,
            rect: [
                shape.rect.loc.x.to_bits(),
                shape.rect.loc.y.to_bits(),
                shape.rect.size.w.to_bits(),
                shape.rect.size.h.to_bits(),
            ],
            radii: shape.radii.map(f64::to_bits),
            opacity: shape.opacity.to_bits(),
            fade: shape.fade.to_bits(),
            scale: shape.scale.to_bits(),
            at_edge: shape.at_edge,
            contrast: glass.contrast,
            clarity: (optics.clarity as f32).to_bits(),
            refraction: refraction.to_bits(),
            bend: optics.bend,
            white: target.white().to_bits(),
            rimmed,
            lens: glass.frost == 0,
            clip: window_clip.clip.map(|(rect, radii)| {
                (
                    [
                        rect.loc.x.to_bits(),
                        rect.loc.y.to_bits(),
                        rect.size.w.to_bits(),
                        rect.size.h.to_bits(),
                    ],
                    radii.map(f64::to_bits),
                )
            }),
            normalize_alpha: window_clip.normalize_alpha,
            bt2020,
            simple_corners,
        }
    }
}

/// A panel Meridian draws on glass itself, as Alt+Tab's, the snap layouts',
/// the performance numbers' and the preview of where a window held at an
/// edge goes are: its tint's element, its glass and its size.
pub struct Panel<'a> {
    pub id: &'a Id,
    pub glass: Glass,
    pub size: Size<f64, Logical>,
    /// All it covers while it grows, in the output's pixels, so that what
    /// is behind is kept and blurred for all of it once.
    pub room: Option<Rectangle<i32, Physical>>,
}

fn card_panel<'a>(
    card: &mut Option<CardGlass>,
    look: &crate::settings::Look,
    id: &'a Id,
    size: Size<f64, Logical>,
    radius: i32,
    room: Option<Rectangle<i32, Physical>>,
) -> Panel<'a> {
    let card = *card.get_or_insert_with(|| CardGlass::for_look(look));
    Panel {
        id,
        glass: card.under(size.to_i32_round(), radius),
        size,
        room,
    }
}

/// The panels Meridian draws on glass on `output`, while glass is on.
pub fn panels<'a>(shell: &'a crate::state::Shell, output: &Output) -> Vec<Panel<'a>> {
    if !shell.desktop.glass {
        return Vec::new();
    }
    let look = &shell.desktop.look;
    let rounded = |radius: f64| look.rounded(radius).round() as i32;
    let mut card = None;
    let mut panels = Vec::new();
    for switcher in [&shell.switcher, &shell.switcher_leaving]
        .into_iter()
        .flatten()
        .filter(|switcher| &switcher.output == output)
    {
        panels.push(Panel {
            id: &switcher.card.fill,
            glass: switcher.glass(look),
            size: switcher.panel.size,
            room: None,
        });
    }
    for layouts in [&shell.snap_layouts, &shell.snap_layouts_leaving]
        .into_iter()
        .flatten()
        .filter(|layouts| &layouts.output == output)
    {
        panels.push(card_panel(
            &mut card,
            look,
            &layouts.card.fill,
            layouts.panel.size,
            rounded(crate::snap_layouts::PANEL_RADIUS),
            None,
        ));
    }
    let now = Instant::now();
    if shell
        .workspaces
        .scratchpad_shown(&output.name(), now)
        .is_some()
    {
        let size = crate::shell::output_area(output).size;
        let card = *card.get_or_insert_with(|| CardGlass::for_look(look));
        panels.push(Panel {
            id: &shell.scratchpad.pane,
            glass: card.across(size),
            size: size.to_f64(),
            room: None,
        });
    }
    if let Some(snapping) = shell
        .snapping
        .as_ref()
        .filter(|snapping| &snapping.output == output)
    {
        let size = snapping.preview(now).size;
        let place = Place {
            origin: crate::shell::output_area(output).loc,
            scale: Scale::from(output.current_scale()),
            area: None,
        };
        panels.push(card_panel(
            &mut card,
            look,
            &snapping.id,
            size,
            rounded(f64::from(crate::window::CORNER_RADIUS)),
            Some(place.physical_rect(snapping.room()).to_i32_up()),
        ));
    }
    if let Some(panel) = &shell.performance.panel {
        panels.push(card_panel(
            &mut card,
            look,
            &panel.ids.tint,
            panel.card_size(),
            rounded(crate::performance::RADIUS),
            None,
        ));
    }
    if let Some(area) = shell.rotate_button.shown(output, now) {
        panels.push(card_panel(
            &mut card,
            look,
            &shell.rotate_button.ids.fill,
            area.size,
            (crate::sensors::rotation::SIZE / 2.0) as i32,
            None,
        ));
    }
    panels
}

/// The glass of a surface that is gone, on a picture of it: a menu that
/// fades as it closes.
pub struct Pictured<'a> {
    /// The picture's element.
    pub id: Id,
    pub glass: &'a Glass,
    /// Where the surface is in the picture, and the picture's size, both
    /// as it was taken.
    pub surface: Point<i32, Logical>,
    pub size: Size<f64, Logical>,
    pub room: Option<Rectangle<i32, Physical>>,
}

/// Optical settings applied to shell glass and in-app window glass.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct GlassOptics {
    pub shell: Optics,
    pub app: Optics,
}

impl GlassOptics {
    /// Optics for an app window (`app == true`) or a shell surface (`app == false`).
    #[must_use]
    pub const fn of(self, app: bool) -> Optics {
        if app { self.app } else { self.shell }
    }
}

struct Found {
    index: usize,
    behind: usize,
    behind_end: Option<usize>,
    glass: Glass,
    placed: Vec<Placed>,
    room: Option<Rectangle<i32, Physical>>,
    within: Option<Rectangle<i32, Physical>>,
    clip: Option<(Rectangle<f64, Physical>, [f64; 4])>,
    app: bool,
}

/// Puts the blur of what is behind each glass surface, each picture of one
/// and each pane of glass of a canvas among the elements right under it,
/// bottom first, so that glass over glass shows it blurred.
#[expect(
    clippy::too_many_arguments,
    reason = "the renderer, the output and what lies under the glass"
)]
pub fn frost(
    renderer: &mut Renderer,
    (output, target): (&Output, &Target),
    (glazed, canvases): (&[WlSurface], &[WlSurface]),
    pictured: &[Pictured<'_>],
    fading_behind: &[(&WlSurface, f32)],
    clear: [f32; 4],
    optics: GlassOptics,
    loupe_view: Option<View>,
    panes: &mut Panes,
    elements: &mut Vec<OutputElement>,
) {
    let Some(size) = output.current_mode().map(|mode| mode.size) else {
        return;
    };
    let whole = Rectangle::from_size(output.current_transform().transform_size(size));
    let mut found: Vec<Found> = glazed
        .iter()
        .filter(|surface| surface.is_alive())
        .filter_map(|surface| find(surface, elements))
        .chain(
            pictured
                .iter()
                .filter_map(|pictured| find_pictured(pictured, elements)),
        )
        .chain(
            canvases
                .iter()
                .filter(|surface| surface.is_alive())
                .flat_map(|surface| {
                    let behind_opacity = fading_behind
                        .iter()
                        .find(|(fading, _)| *fading == surface)
                        .map_or(1.0, |&(_, opacity)| opacity);
                    find_in_canvas(surface, elements, behind_opacity)
                }),
        )
        .collect();
    for shape in found.iter_mut().flat_map(|found| &mut found.placed) {
        let screen = at_edge(shape.rect, whole);
        for (attached, at_screen) in shape.at_edge.iter_mut().zip(screen) {
            *attached |= at_screen;
        }
    }
    glaze_all(
        renderer,
        (target, whole, output.current_scale()),
        found,
        (clear, optics),
        loupe_view,
        panes,
        elements,
    );
}

fn at_edge(rect: Rectangle<f64, Physical>, whole: Rectangle<i32, Physical>) -> [bool; 4] {
    let whole = whole.to_f64();
    // Within the pixel the edge is blended in.
    let near = 0.5;
    [
        rect.loc.y <= whole.loc.y + near,
        rect.loc.x + rect.size.w >= whole.loc.x + whole.size.w - near,
        rect.loc.y + rect.size.h >= whole.loc.y + whole.size.h - near,
        rect.loc.x <= whole.loc.x + near,
    ]
}

/// As [`frost`], the elements of a window drawn alone into a picture
/// `size` large, on nothing: its glass shows what the window draws under
/// it, and nothing past it.
pub fn frost_alone(
    renderer: &mut Renderer,
    target: &Target,
    size: Size<i32, Physical>,
    scale: f64,
    (glazed, canvases): (&[WlSurface], &[WlSurface]),
    optics: Optics,
    elements: &mut Vec<OutputElement>,
) {
    let found: Vec<Found> = glazed
        .iter()
        .filter(|surface| surface.is_alive())
        .filter_map(|surface| find(surface, elements))
        .chain(
            canvases
                .iter()
                .filter(|surface| surface.is_alive())
                .flat_map(|surface| find_in_canvas(surface, elements, 0.0)),
        )
        .collect();
    glaze_all(
        renderer,
        (target, Rectangle::from_size(size), scale),
        found,
        (
            [0.0; 4],
            GlassOptics {
                shell: optics,
                app: optics,
            },
        ),
        None,
        &mut Panes::default(),
        elements,
    );
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ClusterKey {
    behind_end: Option<usize>,
    frost: u32,
    bends: bool,
    app: bool,
    within: Option<Rectangle<i32, Physical>>,
    clip: Option<Rectangle<i32, Physical>>,
}

struct Prepared {
    found: Found,
    key: Id,
    optics: Optics,
    blur: (u32, f32),
    refraction: f32,
    needed: Option<Rectangle<i32, Physical>>,
    extents: Vec<Rectangle<i32, Physical>>,
    cluster_key: Option<ClusterKey>,
}

struct Cluster {
    anchor: Id,
    members: Vec<Prepared>,
    needed: Option<Rectangle<i32, Physical>>,
    optics: Optics,
    blur: (u32, f32),
    within: Option<Rectangle<i32, Physical>>,
}

impl Cluster {
    fn max_index(&self) -> usize {
        self.members
            .iter()
            .map(|member| member.found.index)
            .max()
            .unwrap_or(0)
    }
}

fn prepare_found(
    found: Found,
    elements: &[OutputElement],
    whole: Rectangle<i32, Physical>,
    scale: f64,
    optics: GlassOptics,
) -> Prepared {
    let optics = optics.of(found.app);
    let key = elements[found.index].id;
    let clip = elements[found.index].clip;
    let whole_effective = found
        .within
        .and_then(|within| within.intersection(whole))
        .unwrap_or(whole);
    let refraction = if found.glass.bends {
        optics.refraction as f32
    } else {
        0.0
    };
    let blur = thinned(found.glass.frost, optics.clarity, scale);
    let needed = needed_area(
        &found.placed,
        found.room,
        reach(blur.0, blur.1),
        (refraction, optics.bend),
        whole_effective,
    );
    let extents: Vec<Rectangle<i32, Physical>> = found
        .placed
        .iter()
        .map(|shape| shape.extent().to_i32_up())
        .collect();
    let cluster_key = (found.behind == found.index + 1
        && found.room.is_none()
        && needed.is_some()
        && !extents.is_empty())
    .then_some(ClusterKey {
        behind_end: found.behind_end,
        frost: found.glass.frost,
        bends: found.glass.bends,
        app: found.app,
        within: found.within,
        clip,
    });
    Prepared {
        found,
        key,
        optics,
        blur,
        refraction,
        needed,
        extents,
        cluster_key,
    }
}

fn clipped_extent(
    extent: Rectangle<i32, Physical>,
    clip: Option<Rectangle<i32, Physical>>,
) -> Option<Rectangle<i32, Physical>> {
    match clip {
        Some(clip) => extent.intersection(clip),
        None => Some(extent).filter(|rect| !rect.is_empty()),
    }
}

fn efficient_merge(a: Rectangle<i32, Physical>, b: Rectangle<i32, Physical>) -> bool {
    let merged = a.merge(b);
    let merged_px = pixels(merged);
    let separate_px = pixels(a) + pixels(b);
    if merged_px <= separate_px * 2 {
        return true;
    }
    let max_h = a.size.h.max(b.size.h);
    i64::from(merged.size.h) * 20 <= i64::from(max_h) * 27 && merged_px * 10 <= separate_px * 22
}

fn is_backdrop_band(item: &Prepared) -> bool {
    item.found.glass.contrast == Contrast::None
        && !item.found.placed.is_empty()
        && item
            .found
            .placed
            .iter()
            .all(|shape| shape.fade > 0.0 || shape.at_edge == [true; 4])
}

fn shapes_compatible(a: &[usize], b: &[usize], prepared: &[Prepared]) -> bool {
    for &ia in a {
        for &ib in b {
            let pa = &prepared[ia];
            let pb = &prepared[ib];
            let band_under = (is_backdrop_band(pa) && pa.found.index > pb.found.index)
                || (is_backdrop_band(pb) && pb.found.index > pa.found.index);
            if band_under {
                continue;
            }
            for ea in &pa.extents {
                if pb.extents.iter().any(|eb| ea.overlaps(*eb)) {
                    return false;
                }
            }
        }
    }
    true
}

fn element_on_sibling(
    element_index: usize,
    area: Rectangle<i32, Physical>,
    owner: usize,
    members: &[usize],
    prepared: &[Prepared],
) -> bool {
    members
        .iter()
        .copied()
        .filter(|&other| {
            other != owner
                && !is_backdrop_band(&prepared[other])
                && element_index < prepared[other].found.index
        })
        .any(|other| {
            prepared[other]
                .extents
                .iter()
                .any(|&extent| grown(extent, SIBLING_GLYPH_SLACK).contains_rect(area))
        })
}

fn is_member_shadow(
    element_index: usize,
    element: &OutputElement,
    members: &[usize],
    prepared: &[Prepared],
) -> bool {
    let Draw::Effect { shader, .. } = &element.draw else {
        return false;
    };
    shader.name == box_shadow::SHADER.name
        && members
            .iter()
            .any(|&member| element_index + 1 == prepared[member].found.index)
}

fn overlaps_foreground_member(
    area: Rectangle<i32, Physical>,
    members: &[usize],
    prepared: &[Prepared],
) -> bool {
    members.iter().copied().any(|member| {
        !is_backdrop_band(&prepared[member])
            && prepared[member]
                .extents
                .iter()
                .any(|&extent| extent.overlaps(area))
    })
}

fn is_pictured_band_layer(element: &OutputElement) -> bool {
    if !element.opaque.is_empty() {
        return false;
    }
    match &element.draw {
        Draw::Texture(_) => true,
        Draw::Effect { shader, .. } => shader.name == rounded_texture::SHADER.name,
        Draw::Solid(_) => false,
    }
}

fn band_edge_flags(area: Rectangle<i32, Physical>, visible: Rectangle<i32, Physical>) -> [bool; 4] {
    let slack = SIBLING_GLYPH_SLACK;
    [
        area.loc.y <= visible.loc.y + slack,
        area.loc.x + area.size.w >= visible.loc.x + visible.size.w - slack,
        area.loc.y + area.size.h >= visible.loc.y + visible.size.h - slack,
        area.loc.x <= visible.loc.x + slack,
    ]
}

fn is_cut_band_slice(
    area: Rectangle<i32, Physical>,
    visible: Rectangle<i32, Physical>,
    translucent_solid: bool,
    members: &[usize],
    prepared: &[Prepared],
) -> bool {
    let slack = SIBLING_GLYPH_SLACK;
    if !grown(visible, slack).contains_rect(area) {
        return false;
    }
    let [top, right, bottom, left] = band_edge_flags(area, visible);
    let full_width = area.size.w >= visible.size.w - slack;
    let full_height = area.size.h >= visible.size.h - slack;
    if full_width && full_height {
        return true;
    }
    if translucent_solid {
        if full_width {
            return true;
        }
        let left_inset = area.loc.x - visible.loc.x;
        let right_inset = (visible.loc.x + visible.size.w) - (area.loc.x + area.size.w);
        let trimmed_strip =
            (top || bottom) && (left || right || (left_inset - right_inset).abs() <= slack);
        if trimmed_strip {
            return true;
        }
        let hairline = area.size.h <= BAND_HAIRLINE_MAX_PX || area.size.w <= BAND_HAIRLINE_MAX_PX;
        return hairline && !overlaps_foreground_member(area, members, prepared);
    }
    // Rounded window corner pictures cut from the band touch one horizontal
    // and one vertical edge of the band's visible rectangle.
    (top || bottom) && (left || right)
}

fn is_translucent_band_fill(element: &OutputElement) -> bool {
    if !element.opaque.is_empty() {
        return false;
    }
    match &element.draw {
        Draw::Solid(color) => color[3] * element.alpha < 1.0,
        Draw::Effect { shader, .. } => shader.name == rounded_rect::SHADER.name,
        Draw::Texture(_) => false,
    }
}

fn element_on_backdrop_band(
    element_index: usize,
    element: &OutputElement,
    area: Rectangle<i32, Physical>,
    members: &[usize],
    prepared: &[Prepared],
    elements: &[OutputElement],
) -> bool {
    let translucent_fill = is_translucent_band_fill(element);
    let pictured_band = !translucent_fill && is_pictured_band_layer(element);
    if !translucent_fill && !pictured_band {
        return false;
    }
    members.iter().copied().any(|other| {
        let band = &prepared[other];
        if !is_backdrop_band(band) || element_index >= band.found.index {
            return false;
        }
        let clip = elements[band.found.index].clip;
        band.extents.iter().any(|&extent| {
            let visible = clipped_extent(extent, clip).unwrap_or(extent);
            is_cut_band_slice(area, visible, translucent_fill, members, prepared)
        })
    })
}

fn pane_intervening_clean(
    owner: usize,
    max_behind: usize,
    members: &[usize],
    prepared: &[Prepared],
    elements: &[OutputElement],
) -> bool {
    let Some(needed) = prepared[owner].needed else {
        return false;
    };
    let start = prepared[owner].found.index + 1;
    for (elem_idx, element) in elements.iter().enumerate().take(max_behind).skip(start) {
        if members.iter().any(|&m| prepared[m].found.index == elem_idx) {
            continue;
        }
        let Some(area) = element.area() else {
            continue;
        };
        if area.overlaps(needed)
            && !element_on_sibling(elem_idx, area, owner, members, prepared)
            && !is_member_shadow(elem_idx, element, members, prepared)
            && !element_on_backdrop_band(elem_idx, element, area, members, prepared, elements)
        {
            return false;
        }
    }
    !prepared.iter().enumerate().any(|(other_idx, other)| {
        !members.contains(&other_idx)
            && other.found.index >= start
            && other.found.index < max_behind
            && other.extents.iter().any(|&ext| {
                clipped_extent(ext, elements[other.found.index].clip)
                    .is_some_and(|area| area.overlaps(needed))
            })
    })
}

fn can_coalesce_group(
    members: &[usize],
    prepared: &[Prepared],
    elements: &[OutputElement],
) -> bool {
    let Some(min_index) = members.iter().map(|&m| prepared[m].found.index).min() else {
        return false;
    };
    let Some(max_behind) = members.iter().map(|&m| prepared[m].found.behind).max() else {
        return false;
    };
    if max_behind.saturating_sub(min_index) > MAX_CLUSTER_ELEMENT_SPAN {
        return false;
    }
    members
        .iter()
        .all(|&owner| pane_intervening_clean(owner, max_behind, members, prepared, elements))
}

fn merge_key_chunk(
    chunk: &[usize],
    prepared: &[Prepared],
    elements: &[OutputElement],
) -> Vec<Vec<usize>> {
    let mut groups: Vec<(Vec<usize>, Rectangle<i32, Physical>)> = chunk
        .iter()
        .filter_map(|&idx| Some((vec![idx], prepared[idx].needed?)))
        .collect();
    let mut combined = Vec::new();
    loop {
        let mut best: Option<(usize, usize, i128, i128)> = None;
        for i in 0..groups.len() {
            for j in (i + 1)..groups.len() {
                let (rect_i, rect_j) = (groups[i].1, groups[j].1);
                if !efficient_merge(rect_i, rect_j)
                    || !shapes_compatible(&groups[i].0, &groups[j].0, prepared)
                {
                    continue;
                }
                let merged_px = i128::from(pixels(rect_i.merge(rect_j)));
                let separate_px = i128::from(pixels(rect_i) + pixels(rect_j));
                if best.is_some_and(|(_, _, bm, bs)| merged_px * bs >= bm * separate_px) {
                    continue;
                }
                combined.clear();
                combined.extend_from_slice(&groups[i].0);
                combined.extend_from_slice(&groups[j].0);
                if can_coalesce_group(&combined, prepared, elements) {
                    best = Some((i, j, merged_px, separate_px));
                }
            }
        }
        let Some((i, j, _, _)) = best else {
            break;
        };
        let (other_members, other_rect) = groups.swap_remove(j);
        groups[i].0.extend(other_members);
        groups[i].1 = groups[i].1.merge(other_rect);
    }
    groups.into_iter().map(|(members, _)| members).collect()
}

fn build_clusters(
    prepared: Vec<Prepared>,
    elements: &[OutputElement],
    panes: &Panes,
) -> Vec<Cluster> {
    let mut keyed: Vec<(ClusterKey, Vec<usize>)> = Vec::new();
    let mut index_groups: Vec<Vec<usize>> = Vec::new();
    for (idx, item) in prepared.iter().enumerate() {
        let Some(key) = item.cluster_key else {
            index_groups.push(vec![idx]);
            continue;
        };
        if let Some((_, bucket)) = keyed.iter_mut().find(|(existing, _)| *existing == key) {
            bucket.push(idx);
        } else {
            keyed.push((key, vec![idx]));
        }
    }
    for (_, bucket) in keyed {
        for chunk in bucket.chunks(MAX_CLUSTER_CANDIDATES) {
            index_groups.extend(merge_key_chunk(chunk, &prepared, elements));
        }
    }
    let mut slots: Vec<Option<Prepared>> = prepared.into_iter().map(Some).collect();
    let mut clusters: Vec<Cluster> = index_groups
        .into_iter()
        .filter_map(|group| {
            let mut members: Vec<Prepared> = group
                .into_iter()
                .filter_map(|idx| slots[idx].take())
                .collect();
            if members.is_empty() {
                return None;
            }
            members.sort_by_key(|member| std::cmp::Reverse(member.found.index));
            let anchor = members
                .iter()
                .filter(|member| panes.surfaces.contains_key(&member.key))
                .max_by_key(|member| {
                    (
                        pixels(panes.surfaces[&member.key].backdrop.area),
                        member.found.index,
                    )
                })
                .unwrap_or(&members[0])
                .key;
            let needed = members
                .iter()
                .filter_map(|member| member.needed)
                .reduce(Rectangle::merge);
            let optics = members[0].optics;
            let blur = members[0].blur;
            let within = members[0].found.within;
            Some(Cluster {
                anchor,
                members,
                needed,
                optics,
                blur,
                within,
            })
        })
        .collect();
    clusters.sort_by_key(|cluster| std::cmp::Reverse(cluster.max_index()));
    clusters
}

fn shift_clusters(clusters: &mut VecDeque<Cluster>, spliced: &[(usize, usize)]) {
    for &(splice_index, added) in spliced {
        for cluster in clusters.iter_mut() {
            for member in &mut cluster.members {
                if member.found.index > splice_index {
                    member.found.index += added;
                }
                if member.found.behind > splice_index {
                    member.found.behind += added;
                }
                if let Some(end) = &mut member.found.behind_end
                    && *end > splice_index
                {
                    *end += added;
                }
            }
        }
    }
}

fn glaze_all(
    renderer: &mut Renderer,
    (target, whole, scale): (&Target, Rectangle<i32, Physical>, f64),
    mut found: Vec<Found>,
    (clear, optics): ([f32; 4], GlassOptics),
    loupe_view: Option<View>,
    panes: &mut Panes,
    elements: &mut Vec<OutputElement>,
) {
    found.sort_by_key(|found| std::cmp::Reverse(found.index));
    let active_panes: Vec<Id> = found.iter().map(|found| elements[found.index].id).collect();
    let prepared: Vec<Prepared> = found
        .into_iter()
        .map(|item| prepare_found(item, elements, whole, scale, optics))
        .collect();
    let clusters = build_clusters(prepared, elements, panes);
    let active_backdrops: Vec<Id> = clusters.iter().map(|cluster| cluster.anchor).collect();

    let now = Instant::now();
    let gone: Vec<Id> = panes
        .surfaces
        .keys()
        .filter(|key| !active_backdrops.contains(key))
        .copied()
        .collect();
    for key in gone {
        if let Some(glazed) = panes.surfaces.remove(&key) {
            panes.keep(glazed.backdrop, now);
        }
    }
    panes.slots.retain(|key, _| active_panes.contains(key));
    panes.let_go_of_spare(now);
    let visible_source = loupe_view.and_then(|view| view.to_source_rect(whole, whole.size));

    let mut clusters = VecDeque::from(clusters);
    while let Some(cluster) = clusters.pop_front() {
        let spliced = glaze_cluster(
            renderer,
            (target, whole),
            clear,
            visible_source,
            panes,
            elements,
            &cluster,
        );
        if !spliced.is_empty() {
            shift_clusters(&mut clusters, &spliced);
        }
    }
}

/// Measures what is behind each canvas with a gauge on `output`, among
/// its `elements` before any glass goes in: the canvases to tell, and the
/// lightness to tell each.
pub fn gauge(
    renderer: &mut Renderer,
    output: &Output,
    canvases: &[WlSurface],
    clear: [f32; 4],
    panes: &mut Panes,
    elements: &[OutputElement],
) -> Vec<(WlSurface, u8)> {
    if renderer.device_lost() {
        return Vec::new();
    }
    let Some(size) = output.current_mode().map(|mode| mode.size) else {
        return Vec::new();
    };
    let whole = Rectangle::from_size(output.current_transform().transform_size(size));
    let now = Instant::now();
    let mut seen = Vec::new();
    let mut told = Vec::new();
    for surface in canvases.iter().filter(|surface| surface.is_alive()) {
        let found = with_states(surface, |states| {
            with_canvas(states, |canvas| {
                let placed = canvas.model.gauge.as_ref()?.placed?;
                let floor = elements
                    .iter()
                    .position(|element| element.id == canvas.model.floor)?;
                Some((canvas.model.floor, floor, placed))
            })
            .flatten()
        });
        let Some((key, floor, placed)) = found else {
            continue;
        };
        let Some(area) = placed.to_i32_up().intersection(whole) else {
            continue;
        };
        seen.push(key);
        if panes
            .gauges
            .get(&key)
            .is_none_or(|gauge| gauge.area() != area)
        {
            match Gauge::new(renderer, area, Measure::Light) {
                Ok(gauge) => {
                    panes.gauges.insert(key, gauge);
                }
                Err(error) => {
                    if !error.is_device_lost() {
                        tracing::warn!("cannot measure what is behind a canvas: {error}");
                    }
                    continue;
                }
            }
        }
        let Some(gauge) = panes.gauges.get_mut(&key) else {
            continue;
        };
        if let Some([light, ..]) = gauge.measure(renderer, &elements[floor + 1..], clear, now) {
            told.push((surface.clone(), light));
        }
    }
    panes.gauges.retain(|key, _| seen.contains(key));
    told
}

/// Reads the color along the top of the window each canvas on `output`
/// asks about, among its `elements` before any glass goes in, `rows`
/// telling which rows of which window, if any, a canvas' rectangle in the
/// layout is over: the canvases to tell, and what to tell each.
pub fn tint(
    renderer: &mut Renderer,
    output: &Output,
    canvases: &[WlSurface],
    (clear, elements): ([f32; 4], &[OutputElement]),
    panes: &mut Panes,
    rows: impl Fn(&WlSurface, Rectangle<f64, Logical>) -> Option<Rectangle<f64, Logical>>,
) -> Vec<(WlSurface, Option<[u8; 3]>)> {
    if renderer.device_lost() {
        return Vec::new();
    }
    let Some(size) = output.current_mode().map(|mode| mode.size) else {
        return Vec::new();
    };
    let whole = Rectangle::from_size(output.current_transform().transform_size(size));
    let (scale, origin) = (output.current_scale(), output.current_location().to_f64());
    let now = Instant::now();
    let mut seen = Vec::new();
    let mut told = Vec::new();
    for surface in canvases.iter().filter(|surface| surface.is_alive()) {
        let found = with_states(surface, |states| {
            with_canvas(states, |canvas| {
                let placed = canvas.model.tint.as_ref()?.placed?;
                let floor = elements
                    .iter()
                    .position(|element| element.id == canvas.model.floor)?;
                Some((canvas.model.floor, floor, placed))
            })
            .flatten()
        });
        let Some((key, floor, placed)) = found else {
            continue;
        };
        let at = placed.to_logical(scale);
        let at = Rectangle::new(at.loc + origin, at.size);
        let area = rows(surface, at).and_then(|rows| {
            Rectangle::new(rows.loc - origin, rows.size)
                .to_physical_precise_round(scale)
                .intersection(whole)
        });
        let Some(area) = area else {
            told.push((surface.clone(), None));
            continue;
        };
        seen.push(key);
        if panes
            .tints
            .get(&key)
            .is_none_or(|gauge| gauge.area() != area)
        {
            match Gauge::new(renderer, area, Measure::Tint) {
                Ok(gauge) => {
                    panes.tints.insert(key, gauge);
                }
                Err(error) => {
                    if !error.is_device_lost() {
                        tracing::warn!("cannot read the colour of a window: {error}");
                    }
                    continue;
                }
            }
        }
        let Some(gauge) = panes.tints.get_mut(&key) else {
            continue;
        };
        if let Some(color) = gauge.measure(renderer, &elements[floor + 1..], clear, now) {
            told.push((surface.clone(), Some(color)));
        }
    }
    panes.tints.retain(|key, _| seen.contains(key));
    told
}

fn glaze_cluster(
    renderer: &mut Renderer,
    (target, whole): (&Target, Rectangle<i32, Physical>),
    clear: [f32; 4],
    visible_source: Option<Rectangle<i32, Physical>>,
    panes: &mut Panes,
    elements: &mut Vec<OutputElement>,
    cluster: &Cluster,
) -> Vec<(usize, usize)> {
    // A window's glass blurs only what is within the window, and glass in
    // a group that cuts what is in it only what is within the cut: what is
    // round them is not behind it, and the blur runs on at their edges as
    // it is there.
    let whole = cluster
        .within
        .and_then(|within| within.intersection(whole))
        .unwrap_or(whole);
    let Some(cluster_needed) = cluster.needed else {
        return Vec::new();
    };
    if visible_source.is_some_and(|visible| !cluster_needed.overlaps(visible)) {
        return Vec::new();
    }
    if renderer.device_lost() {
        return Vec::new();
    }
    if let Err(error) = panes.fit(
        renderer,
        cluster.anchor,
        cluster_needed,
        whole,
        cluster.blur,
        backdrop_fourcc(target),
    ) {
        if !error.is_device_lost() {
            tracing::warn!("cannot draw glass: {error}");
        }
        return Vec::new();
    }
    let Some(max_behind) = cluster.members.iter().map(|m| m.found.behind).max() else {
        return Vec::new();
    };
    let behind_end = cluster.members[0].found.behind_end;
    let below = behind_end.map_or(&elements[max_behind..], |end| &elements[max_behind..end]);
    let backdrop_clear = if behind_end.is_some() {
        [0.0; 4]
    } else {
        clear
    };
    let Some(glazed) = panes.surfaces.get_mut(&cluster.anchor) else {
        return Vec::new();
    };
    if let Err(error) = glazed
        .backdrop
        .update(renderer, below, cluster_needed, backdrop_clear)
    {
        if !error.is_device_lost() {
            tracing::warn!("cannot blur what is behind glass: {error}");
        }
        return Vec::new();
    }
    let Some(glazed) = panes.surfaces.get(&cluster.anchor) else {
        return Vec::new();
    };
    let single_member = cluster.members.len() == 1;
    let mut spliced = Vec::with_capacity(cluster.members.len());
    for member in &cluster.members {
        if visible_source
            .is_some_and(|visible| member.needed.is_none_or(|needed| !needed.overlaps(visible)))
        {
            continue;
        }
        let index = member.found.index;
        let added = emit_cluster_member(
            renderer,
            glazed,
            &mut panes.slots,
            member,
            (
                target,
                whole,
                clear,
                cluster.optics,
                visible_source.is_some(),
                single_member,
            ),
            elements,
        );
        if added > 0 {
            spliced.push((index, added));
        }
    }
    spliced
}

fn emit_cluster_member(
    renderer: &mut Renderer,
    glazed: &Glazed,
    all_slots: &mut HashMap<Id, PaneSlots>,
    member: &Prepared,
    (target, whole, clear, optics, magnified, single_member): (
        &Target,
        Rectangle<i32, Physical>,
        [f32; 4],
        Optics,
        bool,
        bool,
    ),
    elements: &mut Vec<OutputElement>,
) -> usize {
    let index = member.found.index;
    let clip = elements[index].clip;
    let slots = all_slots.entry(member.key).or_default();
    let count = member.found.placed.len();
    slots.ids.resize_with(count.max(slots.ids.len()), Id::new);
    slots
        .insides
        .resize_with(count.max(slots.insides.len()), Id::new);
    slots
        .behinds
        .resize_with(count.max(slots.behinds.len()), Id::new);
    let rimmed = member.found.glass.bends
        && (member.found.glass.contrast != Contrast::None || member.found.glass.frost == 0);
    let window_clip = WindowClip {
        clip: member.found.clip,
        normalize_alpha: member.found.behind_end.is_some(),
    };
    let can_cull_behind = single_member
        && count == 1
        && member.found.behind == index + 1
        && member.found.behind_end.is_none()
        && clear[3] >= 1.0
        && *target == Target::SDR;
    let built = build_glazed_elements(
        renderer,
        glazed,
        slots,
        &member.found.placed,
        &member.found.glass,
        (optics, member.refraction, rimmed),
        window_clip,
        (target, whole, magnified),
        can_cull_behind,
    );
    let pane_els: Vec<OutputElement> = built
        .into_iter()
        .map(|element| match clip {
            Some(clip) => element.clipped(clip),
            None => element,
        })
        .collect();
    let added = pane_els.len();
    elements.splice(index + 1..=index, pane_els);
    added
}

#[expect(
    clippy::too_many_arguments,
    reason = "selects baked or live shader glass elements for one surface"
)]
fn build_glazed_elements(
    renderer: &mut Renderer,
    glazed: &Glazed,
    slots: &mut PaneSlots,
    placed: &[Placed],
    glass: &Glass,
    (optics, refraction, rimmed): (Optics, f32, bool),
    window_clip: WindowClip,
    (target, whole, magnified): (&Target, Rectangle<i32, Physical>, bool),
    can_cull_behind: bool,
) -> Vec<OutputElement> {
    if magnified
        && let Some(baked) = baked_pane_elements(
            renderer,
            glazed,
            slots,
            placed,
            glass,
            (optics, refraction, rimmed),
            window_clip,
            (target, whole),
        )
    {
        return baked;
    }
    if !magnified {
        slots.baked.clear();
    }
    pane_elements(
        glazed,
        slots,
        placed,
        glass,
        (optics, refraction),
        window_clip,
        (target, can_cull_behind),
    )
}

fn backdrop_fourcc(target: &Target) -> DrmFourcc {
    if *target == Target::SDR {
        DrmFourcc::Abgr8888
    } else {
        DrmFourcc::Abgr16161616f
    }
}

/// Outward pixels beyond `shape.extent()` sampled by `glass.frag` on `[top, right, bottom, left]`.
fn outward_sample(shape: &Placed, refraction: f32, bend: Bend) -> [i32; 4] {
    let (bezel, bend_px) = shape.bevel(refraction, bend);
    if bend_px <= 0.0 || bezel <= 0.0 {
        return [0; 4];
    }
    let extra = match bend {
        Bend::Outward => shape.bend_reach(refraction, bend),
        // Inward bevel rays fold back into the pane; only edge spill (4 logical px)
        // plus bilinear and 4-tap supersampling footprint reach outside.
        Bend::Inward => (4.0 * shape.scale.max(1.0)).ceil() as i32 + 2,
    };
    shape
        .runs_on()
        .map(|runs_on| if runs_on { 0 } else { extra })
}

fn needed_area(
    placed: &[Placed],
    room: Option<Rectangle<i32, Physical>>,
    blur_reach: i32,
    (refraction, bend): (f32, Bend),
    whole: Rectangle<i32, Physical>,
) -> Option<Rectangle<i32, Physical>> {
    let mut max_outward = 0;
    let mut merged: Option<Rectangle<i32, Physical>> = None;
    for shape in placed {
        let [top, right, bottom, left] = outward_sample(shape, refraction, bend);
        max_outward = max_outward.max(top).max(right).max(bottom).max(left);
        let ext = shape.extent().to_i32_up();
        let rect = Rectangle::new(
            (ext.loc.x - left - blur_reach, ext.loc.y - top - blur_reach).into(),
            (
                ext.size.w + left + right + 2 * blur_reach,
                ext.size.h + top + bottom + 2 * blur_reach,
            )
                .into(),
        );
        merged = Some(merged.map_or(rect, |acc| acc.merge(rect)));
    }
    if let Some(room) = room {
        let rect = grown(room, blur_reach + max_outward);
        merged = Some(merged.map_or(rect, |acc| acc.merge(rect)));
    }
    merged?.intersection(whole)
}

fn sharp_backdrop(backdrop: &Backdrop, frost: u32) -> Option<(Texture, Rc<History>)> {
    (frost > 0).then(|| {
        let (texture, history) = backdrop.behind();
        (texture.clone(), history.clone())
    })
}

#[expect(
    clippy::too_many_arguments,
    reason = "constructs one Pane with backdrop, optics, and optional window clip"
)]
fn build_pane(
    backdrop: &Backdrop,
    (id, inside_id): (Id, Id),
    shape: Placed,
    glass: &Glass,
    (optics, refraction, rimmed): (Optics, f32, bool),
    window_clip: WindowClip,
    white: f32,
    behind: Option<(Id, Texture, Rc<History>)>,
) -> Pane {
    Pane {
        id,
        inside_id,
        blur: backdrop.blurred().clone(),
        history: backdrop.history.clone(),
        area: backdrop.area,
        shape,
        contrast: glass.contrast,
        clarity: optics.clarity as f32,
        refraction,
        bend: optics.bend,
        white,
        rimmed,
        lens: glass.frost == 0,
        clip: window_clip.clip,
        normalize_alpha: window_clip.normalize_alpha,
        behind,
    }
}

fn pane_elements(
    glazed: &Glazed,
    slots: &PaneSlots,
    placed: &[Placed],
    glass: &Glass,
    (optics, refraction): (Optics, f32),
    window_clip: WindowClip,
    (target, can_cull_behind): (&Target, bool),
) -> Vec<OutputElement> {
    let backdrop = &glazed.backdrop;
    let rimmed = glass.bends && (glass.contrast != Contrast::None || glass.frost == 0);
    placed
        .iter()
        .zip(slots.ids.iter().zip(&slots.insides).zip(&slots.behinds))
        .rev()
        .flat_map(|(shape, ((id, inside_id), behind_id))| {
            let sharp_behind = (can_cull_behind && shape.opacity > 0.0 && shape.opacity < 1.0)
                .then(|| {
                    let (texture, history) = backdrop.behind();
                    (*behind_id, texture.clone(), history.clone())
                });
            build_pane(
                backdrop,
                (*id, *inside_id),
                *shape,
                glass,
                (optics, refraction, rimmed),
                window_clip,
                target.white(),
                sharp_behind,
            )
            .elements_for_sharp(target, sharp_backdrop(backdrop, glass.frost))
        })
        .collect()
}

/// Bakes each glass shape at 1x resolution into a cached texture so magnified
/// views sample a plain texture instead of running the refraction shader per
/// magnified screen fragment.
#[expect(
    clippy::too_many_arguments,
    reason = "bakes magnified 1x glass textures for a pane using its shared backdrop and slots"
)]
fn baked_pane_elements(
    renderer: &mut Renderer,
    glazed: &Glazed,
    slots: &mut PaneSlots,
    placed: &[Placed],
    glass: &Glass,
    (optics, refraction, rimmed): (Optics, f32, bool),
    window_clip: WindowClip,
    (target, whole): (&Target, Rectangle<i32, Physical>),
) -> Option<Vec<OutputElement>> {
    let fourcc = backdrop_fourcc(target);
    let blur_count = glazed.backdrop.history.count();
    let behind_count = glazed.backdrop.behind().1.count();
    let backdrop_area = glazed.backdrop.area;
    let simple_corners = renderer.simple_corners;
    slots.baked.resize_with(placed.len(), || None);
    let mut elements = Vec::with_capacity(placed.len());
    for (slot_idx, shape) in placed.iter().enumerate().rev() {
        let Some(area) = (shape.opacity > 0.0)
            .then(|| shape.extent().to_i32_up().intersection(whole))
            .flatten()
        else {
            slots.baked[slot_idx] = None;
            continue;
        };
        let key = BakeKey::of(
            area,
            (glazed.id, backdrop_area, blur_count, behind_count),
            fourcc,
            shape,
            glass,
            (optics, refraction, rimmed),
            window_clip,
            target,
            simple_corners,
        );
        if slots.baked[slot_idx]
            .as_ref()
            .is_none_or(|cached| cached.key != key)
            && let Err(error) = bake_pane_slot(
                renderer,
                glazed,
                slots,
                slot_idx,
                key,
                shape,
                glass,
                (optics, refraction, rimmed),
                window_clip,
                (target, fourcc),
            )
        {
            if !error.is_device_lost() {
                tracing::warn!("cannot cache magnified glass pane: {error}");
            }
            slots.baked[slot_idx] = None;
            return None;
        }
        if let Some(baked) = &slots.baked[slot_idx] {
            elements.push(baked_element(slots.ids[slot_idx], baked));
        }
    }
    Some(elements)
}

#[expect(
    clippy::too_many_arguments,
    reason = "bakes one 1x glass pane into its cached texture slot"
)]
fn bake_pane_slot(
    renderer: &mut Renderer,
    glazed: &Glazed,
    slots: &mut PaneSlots,
    slot_idx: usize,
    key: BakeKey,
    shape: &Placed,
    glass: &Glass,
    (optics, refraction, rimmed): (Optics, f32, bool),
    window_clip: WindowClip,
    (target, fourcc): (&Target, DrmFourcc),
) -> Result<(), VulkanError> {
    let area = key.area;
    let raw = build_pane(
        &glazed.backdrop,
        (slots.ids[slot_idx], slots.insides[slot_idx]),
        *shape,
        glass,
        (optics, refraction, rimmed),
        window_clip,
        target.white(),
        None,
    )
    .elements_for_sharp(target, sharp_backdrop(&glazed.backdrop, glass.frost));
    let opaque: Vec<Rectangle<i32, Physical>> = if shape.opacity >= 1.0 {
        raw.iter()
            .flat_map(|element| element.opaque.iter().copied())
            .filter_map(|rect| rect.intersection(area))
            .collect()
    } else {
        Vec::new()
    };
    let offset = Point::from((-area.loc.x, -area.loc.y));
    let shifted: Vec<OutputElement> = raw
        .into_iter()
        .map(|element| element.clipped(area).moved(offset))
        .collect();
    let wanted_size = (area.size.w.cast_unsigned(), area.size.h.cast_unsigned());
    let reused = slots.baked[slot_idx].take().filter(|cached| {
        cached.texture.size() == wanted_size && cached.texture.format().fourcc == fourcc as u32
    });
    let (texture, history) = match reused {
        Some(cached) => (cached.texture, cached.history),
        None => (
            renderer::texture_of(renderer, "baked glass", fourcc, (area.size.w, area.size.h))?,
            Rc::new(History::default()),
        ),
    };
    scene::record_into(
        renderer,
        &texture,
        shifted,
        area.size,
        Transform::Normal,
        [0.0; 4],
    )?;
    history.changed(vec![Rectangle::from_size(
        (area.size.w, area.size.h).into(),
    )]);
    slots.baked[slot_idx] = Some(BakedPane {
        key,
        texture,
        history,
        opaque,
    });
    Ok(())
}

fn baked_element(id: Id, baked: &BakedPane) -> OutputElement {
    let (width, height) = baked.texture.size();
    let mut element = OutputElement::new(
        id,
        baked.key.area,
        Draw::Texture(Sampled {
            image: baked.texture.clone(),
            src: Rectangle::from_size((f64::from(width), f64::from(height)).into()),
            transform: Transform::Normal,
            content: Some(Content::of(&baked.history)),
        }),
    );
    element.opaque.clone_from(&baked.opaque);
    element
}

fn find(surface: &WlSurface, elements: &[OutputElement]) -> Option<Found> {
    let glass = glass_of(surface)?;
    let id = scene::surface_id(surface);
    let index = elements.iter().position(|element| element.id == id)?;
    let view = scene::view(surface)?;
    place(
        index,
        &elements[index],
        glass,
        Point::default(),
        view.dst.to_f64(),
    )
}

fn is_app_canvas(surface: &WlSurface, has_window: bool) -> bool {
    if has_window {
        return true;
    }
    let mut current = Some(surface.clone());
    for _ in 0..64 {
        let Some(popup) = current.as_ref().and_then(crate::xdg::popup_of) else {
            break;
        };
        current = popup.parent();
    }
    current.is_some_and(|root| crate::xdg::toplevel_of(&root).is_some())
}

fn find_in_canvas(
    surface: &WlSurface,
    elements: &[OutputElement],
    behind_window_opacity: f32,
) -> Vec<Found> {
    let at = |id: Id| elements.iter().position(|element| element.id == id);
    let has_window = with_states(surface, |states| {
        with_canvas(states, |canvas| canvas.model.window.is_some()).unwrap_or(false)
    });
    let app = is_app_canvas(surface, has_window);
    with_states(surface, |states| {
        with_canvas(states, |canvas| {
            canvas
                .model
                .glass
                .iter()
                .filter_map(|pane| {
                    if pane.behind_window && behind_window_opacity <= 0.0 {
                        return None;
                    }
                    let index = at(pane.id)?;
                    let window = canvas.model.window.map(Rectangle::to_i32_round);
                    let within = match (window, elements[index].clip) {
                        (Some(window), Some(cut)) => window.intersection(cut),
                        (window, cut) => window.or(cut),
                    };
                    let floor = at(canvas.model.floor);
                    let content_floor = at(canvas.model.content_floor).or(floor);
                    let behind = if pane.behind_window {
                        floor.map_or(index + 1, |floor| floor + 1)
                    } else {
                        index + 1
                    };
                    let behind_end = (!pane.behind_window && canvas.model.window.is_some())
                        .then_some(content_floor)
                        .flatten()
                        .filter(|&end| end > behind);
                    let opacity_scale = if pane.behind_window {
                        behind_window_opacity.clamp(0.0, 1.0)
                    } else {
                        1.0
                    };
                    Some(Found {
                        index,
                        behind,
                        behind_end,
                        glass: Glass {
                            shapes: Vec::new(),
                            contrast: pane.contrast,
                            frost: pane.frost,
                            bends: true,
                        },
                        placed: vec![Placed {
                            opacity: pane.placed.opacity * elements[index].alpha * opacity_scale,
                            ..pane.placed
                        }],
                        room: None,
                        within,
                        clip: pane.clip,
                        app,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
    })
}

fn find_pictured(pictured: &Pictured<'_>, elements: &[OutputElement]) -> Option<Found> {
    let index = elements
        .iter()
        .position(|element| element.id == pictured.id)?;
    place(
        index,
        &elements[index],
        pictured.glass.clone(),
        pictured.surface,
        pictured.size,
    )
    .map(|found| Found {
        room: pictured.room,
        ..found
    })
}

fn place(
    index: usize,
    element: &OutputElement,
    glass: Glass,
    surface: Point<i32, Logical>,
    size: Size<f64, Logical>,
) -> Option<Found> {
    if size.w <= 0.0 || size.h <= 0.0 {
        return None;
    }
    let geometry = element.geometry.to_f64();
    let stretch = (geometry.size.w / size.w, geometry.size.h / size.h);
    let alpha = element.alpha;
    let placed = glass
        .shapes
        .iter()
        .map(|shape| {
            let rect = shape.rect.to_f64();
            let (x, y) = (
                f64::from(surface.x) + rect.loc.x,
                f64::from(surface.y) + rect.loc.y,
            );
            Placed {
                rect: Rectangle::new(
                    (
                        geometry.loc.x + x * stretch.0,
                        geometry.loc.y + y * stretch.1,
                    )
                        .into(),
                    (rect.size.w * stretch.0, rect.size.h * stretch.1).into(),
                ),
                radii: shape
                    .radii
                    .map(|radius| f64::from(radius) * stretch.0.min(stretch.1)),
                opacity: shape.opacity * alpha,
                fade: 0.0,
                scale: stretch.0.min(stretch.1),
                at_edge: [false; 4],
            }
        })
        .collect();
    Some(Found {
        index,
        behind: index + 1,
        behind_end: None,
        glass,
        placed,
        room: None,
        within: None,
        clip: None,
        app: false,
    })
}

/// A picture blurred as glass blurs what is behind it, at half its size and
/// encoded again, for what shows behind the overview's cards.
///
/// # Errors
/// When the GPU refuses a texture or a pass.
pub fn frosted(renderer: &mut Renderer, picture: &Texture) -> Result<Texture, VulkanError> {
    let (width, height) = picture.size();
    let size = Size::from((width.cast_signed(), height.cast_signed()));
    let mut chain = Chain::new(renderer, size, WALLPAPER_FROST, 1.0, false)?;
    chain.blur(renderer, picture, &[Rectangle::from_size(size)])?;
    let (width, height) = chain.blurred().size();
    let encoded = renderer::texture(
        renderer,
        "frosted wallpaper",
        (width.cast_signed(), height.cast_signed()),
    )?;
    encode(renderer, chain.blurred(), &encoded)?;
    Ok(encoded)
}

/// Draws `blurred`, in light, into `encoded`, as large, encoded again to be
/// drawn as a picture.
///
/// # Errors
/// When the GPU refuses the pass.
fn encode(
    renderer: &mut Renderer,
    blurred: &Texture,
    encoded: &Texture,
) -> Result<(), VulkanError> {
    let (width, height) = blurred.size();
    let size = Size::<f64, Physical>::from((f64::from(width), f64::from(height)));
    scene::pass(
        renderer,
        &glass::SHADER,
        &pane_params(
            size,
            (0.0, 0.0),
            (size.w, size.h),
            ([0.0; 4], 0.0),
            Contrast::None,
            0.0,
            1.0,
        ),
        Some(blurred),
        encoded,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn backdrops_taken(from: i32, to: i32) -> usize {
        let whole = Rectangle::from_size((2880, 1800).into());
        let mut area: Option<Rectangle<i32, Physical>> = None;
        let mut taken = 0;
        for width in (from..=to).step_by(2) {
            let needed = Rectangle::new(((2880 - width) / 2, 800).into(), (width, 160).into());
            if area.is_none_or(|area| !area.contains_rect(needed)) {
                area = Some(backdrop_area(needed, whole, 4, area.is_some()));
                taken += 1;
            }
        }
        taken
    }

    #[test]
    fn glass_growing_all_the_while_takes_a_backdrop_every_few_frames() {
        assert!(
            backdrops_taken(1500, 2100) <= 4,
            "{}",
            backdrops_taken(1500, 2100)
        );
    }

    #[test]
    fn a_backdrop_moved_holds_its_glass_within_the_output() {
        let whole = Rectangle::from_size((2880, 1800).into());
        let size = Size::from((400, 200));
        for needed in [
            Rectangle::new((1000, 900).into(), (300, 150).into()),
            Rectangle::new((2700, 1700).into(), (180, 100).into()),
            Rectangle::new((0, 0).into(), (400, 200).into()),
        ] {
            let area = moved_over(size, needed, whole, 4).expect("room for it");
            assert_eq!(area.size, size);
            assert!(area.contains_rect(needed), "{area:?} {needed:?}");
            assert!(whole.contains_rect(area), "{area:?}");
            assert_eq!((area.loc.x % 16, area.loc.y % 16), (0, 0));
        }
        let larger = Rectangle::new((0, 0).into(), (401, 200).into());
        assert_eq!(moved_over(size, larger, whole, 4), None);
    }

    #[test]
    fn a_backdrop_holds_what_its_glass_needs_within_the_output() {
        let whole = Rectangle::from_size((2880, 1800).into());
        let needed = Rectangle::new((2700, 10).into(), (170, 100).into());
        for outgrew in [false, true] {
            let area = backdrop_area(needed, whole, 4, outgrew);
            assert!(area.contains_rect(needed));
            assert!(whole.contains_rect(area));
        }
    }

    #[test]
    fn fit_and_spare_never_reuse_backdrop_extending_outside_surface_clip() {
        let mut renderer = renderer::open_test_software();
        let mut panes = Panes::default();
        let key = Id::new();
        let tall = Rectangle::new((0, 100).into(), (400, 300).into());
        let short = Rectangle::new((0, 200).into(), (400, 200).into());

        panes
            .fit(
                &mut renderer,
                key,
                tall,
                tall,
                (4, 1.0),
                DrmFourcc::Abgr8888,
            )
            .expect("tall fit");
        panes
            .fit(
                &mut renderer,
                key,
                short,
                short,
                (4, 1.0),
                DrmFourcc::Abgr8888,
            )
            .expect("shrunk fit");
        let kept_area = panes.surfaces[&key].backdrop.area;
        assert!(
            short.contains_rect(kept_area),
            "kept backdrop {kept_area:?} extends outside surface clip {short:?}"
        );

        let spare = Backdrop::new(&mut renderer, tall, (4, 1.0)).expect("tall spare");
        panes.keep(spare, Instant::now());
        let second = Id::new();
        panes
            .fit(
                &mut renderer,
                second,
                short,
                short,
                (4, 1.0),
                DrmFourcc::Abgr8888,
            )
            .expect("spare fit");
        let second_area = panes.surfaces[&second].backdrop.area;
        assert!(
            short.contains_rect(second_area),
            "reused spare backdrop {second_area:?} extends outside surface clip {short:?}"
        );
    }

    #[test]
    fn hdr_target_allocates_fp16_backdrop_and_recreates_on_target_switch() {
        use crate::{color::Description, scene::Draw};

        let mut renderer = renderer::open_test_software();
        let whole = Rectangle::from_size((256, 256).into());
        let rect = Rectangle::new((32.0, 32.0).into(), (128.0, 128.0).into());
        let placed = Placed {
            rect,
            radii: [12.0; 4],
            opacity: 1.0,
            fade: 0.0,
            scale: 1.0,
            at_edge: [false; 4],
        };
        let key = Id::new();
        let bg = Id::new();
        let make_scene = || {
            (
                vec![Found {
                    index: 0,
                    behind: 1,
                    behind_end: None,
                    glass: Glass {
                        shapes: Vec::new(),
                        contrast: Contrast::Dark,
                        frost: 2,
                        bends: false,
                    },
                    placed: vec![placed],
                    room: None,
                    within: None,
                    clip: None,
                    app: false,
                }],
                vec![
                    OutputElement::new(key, rect.to_i32_up(), Draw::Solid([0.0; 4])),
                    OutputElement::new(bg, whole, Draw::Solid([0.2, 0.3, 0.4, 1.0])),
                ],
            )
        };

        let mut panes = Panes::default();
        let hdr = Target::of(Description::hdr(0.01, 1000.0, 203.0));
        let (found, mut elements) = make_scene();
        glaze_all(
            &mut renderer,
            (&hdr, whole, 1.0),
            found,
            ([0.0, 0.0, 0.0, 1.0], GlassOptics::default()),
            None,
            &mut panes,
            &mut elements,
        );
        assert_eq!(
            panes.surfaces[&key].backdrop.behind().0.format().fourcc,
            DrmFourcc::Abgr16161616f as u32,
            "HDR glass backdrop must use 16-bit floating point"
        );

        let (found, mut elements) = make_scene();
        glaze_all(
            &mut renderer,
            (&Target::SDR, whole, 1.0),
            found,
            ([0.0, 0.0, 0.0, 1.0], GlassOptics::default()),
            None,
            &mut panes,
            &mut elements,
        );
        assert_eq!(
            panes.surfaces[&key].backdrop.behind().0.format().fourcc,
            DrmFourcc::Abgr8888 as u32,
            "switching back to SDR must recreate 8-bit glass backdrop"
        );

        let (found, mut elements) = make_scene();
        glaze_all(
            &mut renderer,
            (&hdr, whole, 1.0),
            found,
            ([0.0, 0.0, 0.0, 1.0], GlassOptics::default()),
            None,
            &mut panes,
            &mut elements,
        );
        assert_eq!(
            panes.surfaces[&key].backdrop.behind().0.format().fourcc,
            DrmFourcc::Abgr16161616f as u32,
            "switching back to HDR must not reuse SDR spare or backdrop"
        );
    }

    #[test]
    fn inward_bend_and_attached_edges_keep_backdrop_tight_without_initial_slack() {
        use crate::scene::Draw;

        let mut renderer = renderer::open_test_software();
        let whole = Rectangle::from_size((2880, 1800).into());
        let win_rect = Rectangle::new((565, 287).into(), (1750, 1225).into());
        let page_rect = Rectangle::new((965, 287).into(), (1350, 1225).into());
        let optics = GlassOptics::default();
        let scale = 1.75_f64;
        let bg_id = Id::new();

        let mut measure_area = |rect: Rectangle<i32, Physical>,
                                radii: [f64; 4],
                                at_edge: [bool; 4],
                                within: Rectangle<i32, Physical>| {
            let id = Id::new();
            let mut panes = Panes::default();
            let mut elements = vec![
                OutputElement::new(id, rect, Draw::Solid([0.0; 4])),
                OutputElement::new(bg_id, whole, Draw::Solid([0.1, 0.2, 0.3, 1.0])),
            ];
            glaze_all(
                &mut renderer,
                (&Target::SDR, whole, scale),
                vec![Found {
                    index: 0,
                    behind: 1,
                    behind_end: None,
                    glass: Glass {
                        shapes: Vec::new(),
                        contrast: Contrast::Dark,
                        frost: 3,
                        bends: true,
                    },
                    placed: vec![Placed {
                        rect: rect.to_f64(),
                        radii,
                        opacity: 1.0,
                        fade: 0.0,
                        scale,
                        at_edge,
                    }],
                    room: None,
                    within: Some(within),
                    clip: None,
                    app: true,
                }],
                ([0.0, 0.0, 0.0, 1.0], optics),
                None,
                &mut panes,
                &mut elements,
            );
            panes.surfaces[&id].backdrop.area
        };

        let pill_area = measure_area(
            Rectangle::new((1500, 305).into(), (260, 77).into()),
            [38.5; 4],
            [false; 4],
            win_rect,
        );
        assert!(
            pill_area.size.w <= 400 && pill_area.size.h <= 176,
            "floating inward-bent pill backdrop should omit inward bend_reach and initial SLACK: got {:?}",
            pill_area.size
        );

        let header_area = measure_area(
            Rectangle::new((965, 287).into(), (1350, 105).into()),
            [0.0; 4],
            [true, true, false, true],
            page_rect,
        );
        assert!(
            header_area.size.w <= 1350 && header_area.size.h <= 176,
            "docked header backdrop should stay tight on bottom and omit initial SLACK: got {:?}",
            header_area.size
        );
    }

    #[test]
    fn static_behind_window_sidebar_skips_reblur_when_adjacent_page_scrolls() {
        use crate::scene::Draw;

        let mut renderer = renderer::open_test_software();
        let whole = Rectangle::from_size((1280, 720).into());
        let win_rect = Rectangle::new((100, 60).into(), (1000, 600).into());
        let sidebar_rect = Rectangle::new((108, 68).into(), (240, 584).into());
        let pill_rect = Rectangle::new((600, 76).into(), (180, 44).into());
        let optics = GlassOptics::default();

        let sidebar_id = Id::new();
        let pill_id = Id::new();
        let card_id = Id::new();
        let floor_id = Id::new();
        let wallpaper_id = Id::new();
        let mut panes = Panes::default();

        let run_frame = |renderer: &mut Renderer, panes: &mut Panes, card_y: i32| {
            let mut elements = vec![
                OutputElement::new(sidebar_id, sidebar_rect, Draw::Solid([0.0; 4])),
                OutputElement::new(pill_id, pill_rect, Draw::Solid([0.0; 4])),
                OutputElement::new(
                    card_id,
                    Rectangle::new((420, card_y).into(), (600, 200).into()),
                    Draw::Solid([0.8, 0.4, 0.2, 1.0]),
                ),
                OutputElement::new(floor_id, win_rect, Draw::Solid([0.12, 0.12, 0.14, 1.0])),
                OutputElement::new(wallpaper_id, whole, Draw::Solid([0.05, 0.34, 0.38, 1.0])),
            ];
            let found = vec![
                Found {
                    index: 0,
                    behind: 4, // behind_window -> starts below floor (wallpaper only)
                    behind_end: None,
                    glass: Glass {
                        shapes: Vec::new(),
                        contrast: Contrast::Dark,
                        frost: 3,
                        bends: true,
                    },
                    placed: vec![Placed {
                        rect: sidebar_rect.to_f64(),
                        radii: [12.0; 4],
                        opacity: 1.0,
                        fade: 0.0,
                        scale: 1.0,
                        at_edge: [false; 4],
                    }],
                    room: None,
                    within: Some(win_rect),
                    clip: None,
                    app: true,
                },
                Found {
                    index: 1,
                    behind: 2, // inside window -> over scrolling card
                    behind_end: Some(3),
                    glass: Glass {
                        shapes: Vec::new(),
                        contrast: Contrast::Dark,
                        frost: 3,
                        bends: true,
                    },
                    placed: vec![Placed {
                        rect: pill_rect.to_f64(),
                        radii: [22.0; 4],
                        opacity: 1.0,
                        fade: 0.0,
                        scale: 1.0,
                        at_edge: [false; 4],
                    }],
                    room: None,
                    within: Some(win_rect),
                    clip: None,
                    app: true,
                },
            ];
            glaze_all(
                renderer,
                (&Target::SDR, whole, 1.0),
                found,
                ([0.0, 0.0, 0.0, 1.0], optics),
                None,
                panes,
                &mut elements,
            );
        };

        run_frame(&mut renderer, &mut panes, 80);
        let sidebar_gen_1 = panes.surfaces[&sidebar_id].backdrop.history.count();
        let pill_gen_1 = panes.surfaces[&pill_id].backdrop.history.count();

        run_frame(&mut renderer, &mut panes, 100);
        let sidebar_gen_2 = panes.surfaces[&sidebar_id].backdrop.history.count();
        let pill_gen_2 = panes.surfaces[&pill_id].backdrop.history.count();

        assert_eq!(
            sidebar_gen_1, sidebar_gen_2,
            "static behind_window floating sidebar must not re-blur when adjacent page scrolls"
        );
        assert!(
            pill_gen_2 > pill_gen_1,
            "floating toolbar pill over scrolling card must re-blur"
        );
    }

    #[test]
    fn outward_bend_preserves_outward_reach_on_unattached_edges_only() {
        let shape = Placed {
            rect: Rectangle::new((200.0, 200.0).into(), (400.0, 100.0).into()),
            radii: [0.0; 4],
            opacity: 1.0,
            fade: 0.0,
            scale: 1.75,
            at_edge: [true, false, false, true],
        };
        let outward = outward_sample(&shape, 0.5, Bend::Outward);
        let reach_out = shape.bend_reach(0.5, Bend::Outward);
        assert_eq!(outward, [0, reach_out, reach_out, 0]);

        let inward = outward_sample(&shape, 0.5, Bend::Inward);
        assert_eq!(inward, [0, 9, 9, 0]);
        assert!(inward[2] < shape.bend_reach(0.5, Bend::Inward));
    }

    fn loupe_glass_scene(
        whole: Rectangle<i32, Physical>,
        top_rect: Rectangle<i32, Physical>,
        dock_rect: Rectangle<i32, Physical>,
        [top_id, dock_id, bg_id]: [Id; 3],
        bg_color: [f32; 4],
    ) -> (Vec<Found>, Vec<OutputElement>) {
        let pane_glass = || Glass {
            shapes: Vec::new(),
            contrast: Contrast::Dark,
            frost: 3,
            bends: true,
        };
        let found = vec![
            Found {
                index: 0,
                behind: 2,
                behind_end: None,
                glass: pane_glass(),
                placed: vec![Placed {
                    rect: top_rect.to_f64(),
                    radii: [0.0; 4],
                    opacity: 1.0,
                    fade: 0.0,
                    scale: 1.75,
                    at_edge: [true, true, false, true],
                }],
                room: None,
                within: None,
                clip: None,
                app: false,
            },
            Found {
                index: 1,
                behind: 2,
                behind_end: None,
                glass: pane_glass(),
                placed: vec![Placed {
                    rect: dock_rect.to_f64(),
                    radii: [42.0; 4],
                    opacity: 1.0,
                    fade: 0.0,
                    scale: 1.75,
                    at_edge: [false; 4],
                }],
                room: None,
                within: None,
                clip: None,
                app: false,
            },
        ];
        let elements = vec![
            OutputElement::new(top_id, top_rect, Draw::Solid([0.0; 4])),
            OutputElement::new(dock_id, dock_rect, Draw::Solid([0.0; 4])),
            OutputElement::new(bg_id, whole, Draw::Solid(bg_color)),
        ];
        (found, elements)
    }

    #[test]
    fn magnified_view_culls_off_viewport_glass_and_caches_baked_pane_texture() {
        let mut renderer = renderer::open_test_software();
        let whole = Rectangle::from_size((2880, 1800).into());
        let top_rect = Rectangle::new((0, 0).into(), (2880, 48).into());
        let dock_rect = Rectangle::new((890, 1620).into(), (1100, 130).into());
        let optics = GlassOptics::default();
        let ids = [Id::new(), Id::new(), Id::new()];
        let [top_id, dock_id, _] = ids;
        let bg = [0.05, 0.34, 0.38, 1.0];
        let mut panes = Panes::default();

        // Warm 1x frame so both top panel and dock have cached backdrops.
        let (found, mut elements) = loupe_glass_scene(whole, top_rect, dock_rect, ids, bg);
        glaze_all(
            &mut renderer,
            (&Target::SDR, whole, 1.75),
            found,
            ([0.0, 0.0, 0.0, 1.0], optics),
            None,
            &mut panes,
            &mut elements,
        );
        let top_gen_before = panes.surfaces[&top_id].backdrop.history.count();

        // Zoom 3.8x over the dock only.
        let zoom_a = View::normalized(Point::from((900.0, 1320.0)), 3.8, whole.size);
        let (found, mut elements) = loupe_glass_scene(whole, top_rect, dock_rect, ids, bg);
        glaze_all(
            &mut renderer,
            (&Target::SDR, whole, 1.75),
            found,
            ([0.0, 0.0, 0.0, 1.0], optics),
            zoom_a,
            &mut panes,
            &mut elements,
        );
        assert!(panes.surfaces.contains_key(&top_id));
        assert_eq!(
            panes.surfaces[&top_id].backdrop.history.count(),
            top_gen_before
        );
        let dock_baked_el = elements
            .iter()
            .find(|el| el.geometry == dock_rect && matches!(el.draw, Draw::Texture(_)))
            .expect("magnified dock must emit cached 1x texture element");
        assert!(
            !dock_baked_el.opaque.is_empty(),
            "opaque interior preserved for culling behind baked glass"
        );
        assert!(
            elements
                .iter()
                .all(|el| !matches!(el.draw, Draw::Effect { .. })),
            "magnified pass must not invoke glass::SHADER per magnified fragment"
        );
        let bake_count_1 = panes.slots[&dock_id].baked[0]
            .as_ref()
            .expect("baked slot")
            .history
            .count();

        // Pan 4 px over static dock: cached baked texture is reused with zero re-bake.
        let zoom_b = View::normalized(Point::from((904.0, 1320.0)), 3.8, whole.size);
        let (found, mut elements) = loupe_glass_scene(whole, top_rect, dock_rect, ids, bg);
        glaze_all(
            &mut renderer,
            (&Target::SDR, whole, 1.75),
            found,
            ([0.0, 0.0, 0.0, 1.0], optics),
            zoom_b,
            &mut panes,
            &mut elements,
        );
        let bake_count_2 = panes.slots[&dock_id].baked[0]
            .as_ref()
            .expect("baked slot")
            .history
            .count();
        assert_eq!(
            bake_count_1, bake_count_2,
            "panning over static glass must reuse baked texture without re-baking"
        );

        // Reset back to 1.0x: baked textures are freed and live shader panes return.
        let (found, mut elements) = loupe_glass_scene(whole, top_rect, dock_rect, ids, bg);
        glaze_all(
            &mut renderer,
            (&Target::SDR, whole, 1.75),
            found,
            ([0.0, 0.0, 0.0, 1.0], optics),
            None,
            &mut panes,
            &mut elements,
        );
        assert!(
            panes.slots[&dock_id].baked.is_empty(),
            "returning to 1.0x must release cached baked glass textures"
        );
        assert!(
            elements
                .iter()
                .any(|el| matches!(el.draw, Draw::Effect { .. })),
            "1.0x rendering restores direct glass shader elements"
        );
    }

    fn intra_window_found(
        index: usize,
        behind_end: usize,
        rect: Rectangle<i32, Physical>,
        within: Rectangle<i32, Physical>,
        scale: f64,
    ) -> Found {
        Found {
            index,
            behind: index + 1,
            behind_end: Some(behind_end),
            glass: Glass {
                shapes: Vec::new(),
                contrast: Contrast::Light,
                frost: 3,
                bends: true,
            },
            placed: vec![Placed {
                rect: rect.to_f64(),
                radii: [20.0; 4],
                opacity: 1.0,
                fade: 0.0,
                scale,
                at_edge: [false; 4],
            }],
            room: None,
            within: Some(within),
            clip: None,
            app: true,
        }
    }

    fn sibling_buttons_frame(
        button_rects: &[Rectangle<i32, Physical>; 4],
        glass_ids: &[Id; 4],
        glyph_ids: &[Id; 4],
        (card_id, floor_id): (Id, Id),
        win_rect: Rectangle<i32, Physical>,
        scale: f64,
        count: usize,
    ) -> (Vec<Found>, Vec<OutputElement>) {
        let mut elements = Vec::new();
        let mut found = Vec::new();
        let behind_end = count * 2 + 1;
        for slot in (4 - count..4).rev() {
            let rect = button_rects[slot];
            let glyph_rect =
                Rectangle::new((rect.loc.x + 16, rect.loc.y + 16).into(), (24, 24).into());
            elements.push(OutputElement::new(
                glyph_ids[slot],
                glyph_rect,
                Draw::Solid([0.1, 0.1, 0.1, 1.0]),
            ));
            let marker_index = elements.len();
            elements.push(OutputElement::new(
                glass_ids[slot],
                Rectangle::new(rect.loc, (0, 0).into()),
                Draw::Solid([0.0; 4]),
            ));
            found.push(intra_window_found(
                marker_index,
                behind_end,
                rect,
                win_rect,
                scale,
            ));
        }
        elements.push(OutputElement::new(
            card_id,
            Rectangle::new((120, 100).into(), (1160, 400).into()),
            Draw::Solid([0.2, 0.5, 0.8, 1.0]),
        ));
        elements.push(OutputElement::new(
            floor_id,
            win_rect,
            Draw::Solid([0.95, 0.96, 0.96, 1.0]),
        ));
        (found, elements)
    }

    #[test]
    fn sibling_intra_window_glass_panes_coalesce_into_one_shared_backdrop() {
        let mut renderer = renderer::open_test_software();
        let whole = Rectangle::from_size((1600, 900).into());
        let win_rect = Rectangle::new((100, 100).into(), (1200, 700).into());
        let scale = 1.75_f64;
        let optics = GlassOptics::default();
        let button_rects = [
            Rectangle::new((970, 116).into(), (56, 56).into()),
            Rectangle::new((1040, 116).into(), (56, 56).into()),
            Rectangle::new((1110, 116).into(), (56, 56).into()),
            Rectangle::new((1180, 116).into(), (56, 56).into()),
        ];
        let glass_ids = [Id::new(), Id::new(), Id::new(), Id::new()];
        let glyph_ids = [Id::new(), Id::new(), Id::new(), Id::new()];
        let bg_ids = (Id::new(), Id::new());

        let mut panes = Panes::default();
        let (found, mut elements) = sibling_buttons_frame(
            &button_rects,
            &glass_ids,
            &glyph_ids,
            bg_ids,
            win_rect,
            scale,
            4,
        );
        glaze_all(
            &mut renderer,
            (&Target::SDR, whole, scale),
            found,
            ([0.0, 0.0, 0.0, 1.0], optics),
            None,
            &mut panes,
            &mut elements,
        );
        assert_eq!(
            panes.surfaces.len(),
            1,
            "4 adjacent floating window buttons must share 1 Backdrop"
        );

        let mut frame1_pane_ids = Vec::new();
        for slot in 0..4 {
            let glyph_pos = elements
                .iter()
                .position(|el| el.id == glyph_ids[slot])
                .expect("glyph present");
            let marker_pos = elements
                .iter()
                .position(|el| el.id == glass_ids[slot])
                .expect("marker present");
            assert!(glyph_pos < marker_pos);
            let spliced = &elements[marker_pos + 1];
            assert!(matches!(spliced.draw, Draw::Effect { .. }));
            assert_eq!(spliced.geometry, button_rects[slot]);
            frame1_pane_ids.push(spliced.id);
        }

        let (found, mut elements) = sibling_buttons_frame(
            &button_rects,
            &glass_ids,
            &glyph_ids,
            bg_ids,
            win_rect,
            scale,
            3,
        );
        glaze_all(
            &mut renderer,
            (&Target::SDR, whole, scale),
            found,
            ([0.0, 0.0, 0.0, 1.0], optics),
            None,
            &mut panes,
            &mut elements,
        );
        assert_eq!(panes.surfaces.len(), 1);
        for slot in 1..4 {
            let marker_pos = elements
                .iter()
                .position(|el| el.id == glass_ids[slot])
                .expect("marker present");
            assert_eq!(
                elements[marker_pos + 1].id,
                frame1_pane_ids[slot],
                "pane OutputElement Id must stay stable when a sibling disappears"
            );
        }
    }

    #[test]
    fn overlapping_upper_glass_popover_does_not_coalesce_with_toolbar() {
        let mut renderer = renderer::open_test_software();
        let whole = Rectangle::from_size((1600, 900).into());
        let win_rect = Rectangle::new((100, 100).into(), (1200, 700).into());
        let scale = 1.0_f64;
        let optics = GlassOptics::default();

        let pop_rect = Rectangle::new((560, 110).into(), (200, 160).into());
        let left_rect = Rectangle::new((500, 116).into(), (80, 44).into());
        let right_rect = Rectangle::new((592, 116).into(), (80, 44).into());
        let (pop_id, left_id, right_id, card_id, floor_id) =
            (Id::new(), Id::new(), Id::new(), Id::new(), Id::new());

        let mut elements = vec![
            OutputElement::new(
                pop_id,
                Rectangle::new(pop_rect.loc, (0, 0).into()),
                Draw::Solid([0.0; 4]),
            ),
            OutputElement::new(
                right_id,
                Rectangle::new(right_rect.loc, (0, 0).into()),
                Draw::Solid([0.0; 4]),
            ),
            OutputElement::new(
                left_id,
                Rectangle::new(left_rect.loc, (0, 0).into()),
                Draw::Solid([0.0; 4]),
            ),
            OutputElement::new(card_id, win_rect, Draw::Solid([0.2, 0.4, 0.7, 1.0])),
            OutputElement::new(floor_id, win_rect, Draw::Solid([0.9, 0.9, 0.9, 1.0])),
        ];
        let found = vec![
            intra_window_found(0, 4, pop_rect, win_rect, scale),
            intra_window_found(1, 4, right_rect, win_rect, scale),
            intra_window_found(2, 4, left_rect, win_rect, scale),
        ];

        let mut panes = Panes::default();
        glaze_all(
            &mut renderer,
            (&Target::SDR, whole, scale),
            found,
            ([0.0, 0.0, 0.0, 1.0], optics),
            None,
            &mut panes,
            &mut elements,
        );
        assert_eq!(
            panes.surfaces.len(),
            2,
            "overlapping popover must get its own Backdrop while toolbar siblings coalesce"
        );
        assert!(panes.surfaces.contains_key(&pop_id));
    }

    #[test]
    fn intervening_opaque_element_overlapping_needed_area_blocks_coalescing() {
        let mut renderer = renderer::open_test_software();
        let whole = Rectangle::from_size((1600, 900).into());
        let win_rect = Rectangle::new((100, 100).into(), (1200, 700).into());
        let scale = 1.0_f64;
        let optics = GlassOptics::default();

        let top_rect = Rectangle::new((200, 120).into(), (80, 44).into());
        let bot_rect = Rectangle::new((300, 120).into(), (80, 44).into());
        let blocker_rect = Rectangle::new((220, 120).into(), (120, 44).into());
        let (top_id, blocker_id, bot_id, card_id, floor_id) =
            (Id::new(), Id::new(), Id::new(), Id::new(), Id::new());

        let mut elements = vec![
            OutputElement::new(
                top_id,
                Rectangle::new(top_rect.loc, (0, 0).into()),
                Draw::Solid([0.0; 4]),
            ),
            OutputElement::new(blocker_id, blocker_rect, Draw::Solid([1.0, 0.0, 0.0, 1.0])),
            OutputElement::new(
                bot_id,
                Rectangle::new(bot_rect.loc, (0, 0).into()),
                Draw::Solid([0.0; 4]),
            ),
            OutputElement::new(card_id, win_rect, Draw::Solid([0.1, 0.2, 0.8, 1.0])),
            OutputElement::new(floor_id, win_rect, Draw::Solid([0.9, 0.9, 0.9, 1.0])),
        ];
        let found = vec![
            intra_window_found(0, 4, top_rect, win_rect, scale),
            intra_window_found(2, 4, bot_rect, win_rect, scale),
        ];

        let mut panes = Panes::default();
        glaze_all(
            &mut renderer,
            (&Target::SDR, whole, scale),
            found,
            ([0.0, 0.0, 0.0, 1.0], optics),
            None,
            &mut panes,
            &mut elements,
        );
        assert_eq!(
            panes.surfaces.len(),
            2,
            "opaque element between panes overlapping upper needed area must block coalescing"
        );
    }

    #[test]
    fn distant_intra_window_glass_panes_keep_separate_backdrops() {
        let mut renderer = renderer::open_test_software();
        let whole = Rectangle::from_size((1600, 900).into());
        let win_rect = Rectangle::new((100, 100).into(), (1200, 700).into());
        let scale = 1.0_f64;
        let optics = GlassOptics::default();

        let top_rect = Rectangle::new((120, 116).into(), (120, 44).into());
        let bottom_rect = Rectangle::new((1060, 730).into(), (180, 40).into());
        let (top_id, bottom_id, card_id, floor_id) = (Id::new(), Id::new(), Id::new(), Id::new());

        let mut elements = vec![
            OutputElement::new(
                bottom_id,
                Rectangle::new(bottom_rect.loc, (0, 0).into()),
                Draw::Solid([0.0; 4]),
            ),
            OutputElement::new(
                top_id,
                Rectangle::new(top_rect.loc, (0, 0).into()),
                Draw::Solid([0.0; 4]),
            ),
            OutputElement::new(card_id, win_rect, Draw::Solid([0.2, 0.4, 0.6, 1.0])),
            OutputElement::new(floor_id, win_rect, Draw::Solid([0.9, 0.9, 0.9, 1.0])),
        ];
        let found = vec![
            intra_window_found(0, 3, bottom_rect, win_rect, scale),
            intra_window_found(1, 3, top_rect, win_rect, scale),
        ];

        let mut panes = Panes::default();
        glaze_all(
            &mut renderer,
            (&Target::SDR, whole, scale),
            found,
            ([0.0, 0.0, 0.0, 1.0], optics),
            None,
            &mut panes,
            &mut elements,
        );
        assert_eq!(
            panes.surfaces.len(),
            2,
            "distant panes must stay in separate backdrops to avoid blurring empty interior"
        );
    }

    #[test]
    fn intervening_non_cluster_glass_pane_blocks_coalescing() {
        let mut renderer = renderer::open_test_software();
        let whole = Rectangle::from_size((1600, 900).into());
        let win_rect = Rectangle::new((100, 100).into(), (1200, 700).into());
        let scale = 1.0_f64;
        let optics = GlassOptics::default();

        let top_rect = Rectangle::new((200, 120).into(), (80, 44).into());
        let mid_rect = Rectangle::new((230, 120).into(), (90, 44).into());
        let bot_rect = Rectangle::new((300, 120).into(), (80, 44).into());
        let (top_id, mid_id, bot_id, card_id, floor_id) =
            (Id::new(), Id::new(), Id::new(), Id::new(), Id::new());

        let mut mid = intra_window_found(1, 4, mid_rect, win_rect, scale);
        mid.glass.frost = 0;

        let mut elements = vec![
            OutputElement::new(
                top_id,
                Rectangle::new(top_rect.loc, (0, 0).into()),
                Draw::Solid([0.0; 4]),
            ),
            OutputElement::new(
                mid_id,
                Rectangle::new(mid_rect.loc, (0, 0).into()),
                Draw::Solid([0.0; 4]),
            ),
            OutputElement::new(
                bot_id,
                Rectangle::new(bot_rect.loc, (0, 0).into()),
                Draw::Solid([0.0; 4]),
            ),
            OutputElement::new(card_id, win_rect, Draw::Solid([0.1, 0.2, 0.8, 1.0])),
            OutputElement::new(floor_id, win_rect, Draw::Solid([0.9, 0.9, 0.9, 1.0])),
        ];
        let found = vec![
            intra_window_found(0, 4, top_rect, win_rect, scale),
            mid,
            intra_window_found(2, 4, bot_rect, win_rect, scale),
        ];

        let mut panes = Panes::default();
        glaze_all(
            &mut renderer,
            (&Target::SDR, whole, scale),
            found,
            ([0.0, 0.0, 0.0, 1.0], optics),
            None,
            &mut panes,
            &mut elements,
        );
        assert_eq!(
            panes.surfaces.len(),
            3,
            "non-cluster glass pane between siblings overlapping upper needed area must prevent coalescing"
        );
    }

    #[test]
    fn build_pane_attaches_sharp_backdrop_for_frosted_glass_and_tracks_behind_in_bake_key() {
        let mut renderer = renderer::open_test_software();
        let area = Rectangle::from_size((128, 128).into());
        let frosted_backdrop = Backdrop::new(&mut renderer, area, (3, 1.0)).expect("frosted");
        let lens_backdrop = Backdrop::new(&mut renderer, area, (0, 0.0)).expect("lens");
        let shape = Placed {
            rect: Rectangle::new((16.0, 16.0).into(), (96.0, 96.0).into()),
            radii: [16.0; 4],
            opacity: 1.0,
            fade: 0.0,
            scale: 1.0,
            at_edge: [false; 4],
        };
        let window_clip = WindowClip {
            clip: None,
            normalize_alpha: false,
        };
        let frosted_glass = Glass {
            shapes: Vec::new(),
            contrast: Contrast::Dark,
            frost: 3,
            bends: true,
        };
        let lens_glass = Glass {
            frost: 0,
            ..frosted_glass.clone()
        };
        let optics = Optics::default();

        assert!(sharp_backdrop(&frosted_backdrop, frosted_glass.frost).is_some());
        let frosted_els = build_pane(
            &frosted_backdrop,
            (Id::new(), Id::new()),
            shape,
            &frosted_glass,
            (optics, 0.5, true),
            window_clip,
            1.0,
            None,
        )
        .elements_for_sharp(
            &Target::SDR,
            sharp_backdrop(&frosted_backdrop, frosted_glass.frost),
        );
        assert!(matches!(
            frosted_els[0].draw,
            Draw::Effect {
                input: crate::scene::Input::DualTexture { .. },
                ..
            }
        ));

        assert!(sharp_backdrop(&lens_backdrop, lens_glass.frost).is_none());
        let lens_els = build_pane(
            &lens_backdrop,
            (Id::new(), Id::new()),
            shape,
            &lens_glass,
            (optics, 0.5, true),
            window_clip,
            1.0,
            None,
        )
        .elements_for_sharp(
            &Target::SDR,
            sharp_backdrop(&lens_backdrop, lens_glass.frost),
        );
        assert!(matches!(
            lens_els[0].draw,
            Draw::Effect {
                input: crate::scene::Input::Texture(_),
                ..
            }
        ));

        let backdrop_id = Id::new();
        let key_a = BakeKey::of(
            area,
            (backdrop_id, area, 1, 1),
            DrmFourcc::Abgr8888,
            &shape,
            &frosted_glass,
            (optics, 0.5, true),
            window_clip,
            &Target::SDR,
            false,
        );
        let key_b = BakeKey::of(
            area,
            (backdrop_id, area, 1, 2),
            DrmFourcc::Abgr8888,
            &shape,
            &frosted_glass,
            (optics, 0.5, true),
            window_clip,
            &Target::SDR,
            false,
        );
        assert_ne!(
            key_a, key_b,
            "baked pane cache key must invalidate when behind_history advances"
        );
    }

    #[test]
    fn sliding_glass_backdrop_keeps_kawase_grid_alignment_and_avoids_per_frame_moves() {
        let mut renderer = renderer::open_test_software();
        let mut panes = Panes::default();
        let key = Id::new();
        let whole = Rectangle::from_size((2880, 1800).into());
        let blur = (3_u32, 1.0_f32);
        let unit = 1_i32 << blur.0;

        let mut last_area = None;
        let mut last_id = None;
        let mut updates = 0_usize;
        let mut reallocs = 0_usize;
        for step in 0..40 {
            let needed = Rectangle::new((1650 + step * 2, 1650).into(), (260, 150).into());
            panes
                .fit(&mut renderer, key, needed, whole, blur, DrmFourcc::Abgr8888)
                .expect("fit sliding glass");
            let glazed = &panes.surfaces[&key];
            let area = glazed.backdrop.area;
            assert!(
                area.contains_rect(needed),
                "step {step}: {area:?} vs {needed:?}"
            );
            assert!(whole.contains_rect(area), "step {step}: {area:?}");
            assert_eq!(
                (area.loc.x % unit, area.loc.y % unit),
                (0, 0),
                "step {step}: backdrop origin {:?} broke 1<<{} Kawase phase lock",
                area.loc,
                blur.0
            );
            if last_area.replace(area) != Some(area) {
                updates += 1;
            }
            if last_id.replace(glazed.id) != Some(glazed.id) {
                reallocs += 1;
            }
        }
        assert_eq!(
            reallocs, 2,
            "expected one initial backdrop plus one slack upgrade, got {reallocs} allocations"
        );
        assert!(
            updates <= 3,
            "sliding glass backdrop moved or reallocated {updates} times across 80 px of travel"
        );
    }

    #[test]
    fn moved_over_stays_phase_locked_across_long_horizontal_travel() {
        let whole = Rectangle::from_size((2880, 1800).into());
        let size = Size::from((400, 200));
        let unit = 1_i32 << 3;
        for x in (100..=2400).step_by(3) {
            let needed = Rectangle::new((x, 1650).into(), (260, 150).into());
            let area = moved_over(size, needed, whole, 3).expect("aligned move");
            assert!(area.contains_rect(needed));
            assert!(whole.contains_rect(area));
            assert_eq!((area.loc.x % unit, area.loc.y % unit), (0, 0));
        }
    }

    #[test]
    fn fading_top_veil_coalesces_with_floating_toolbar_pills_unless_blocked() {
        let mut renderer = renderer::open_test_software();
        let whole = Rectangle::from_size((1600, 900).into());
        let win_rect = Rectangle::new((100, 100).into(), (1200, 700).into());
        let scale = 1.0_f64;
        let optics = GlassOptics::default();

        let veil_rect = Rectangle::new((100, 100).into(), (1200, 56).into());
        let left_pill = Rectangle::new((120, 110).into(), (80, 36).into());
        let right_pill = Rectangle::new((1080, 110).into(), (100, 36).into());
        let make_veil = |index: usize, behind_end: usize| {
            let mut found = intra_window_found(index, behind_end, veil_rect, win_rect, scale);
            found.glass.contrast = Contrast::None;
            found.placed[0].fade = 56.0;
            found.placed[0].at_edge = [true; 4];
            found
        };

        // Clean stack: floating pills over fading top-edge blur veil coalesce into one backdrop.
        let (r_id, l_id, v_id, card_id, floor_id) =
            (Id::new(), Id::new(), Id::new(), Id::new(), Id::new());
        let mut elements = vec![
            OutputElement::new(
                r_id,
                Rectangle::new(right_pill.loc, (0, 0).into()),
                Draw::Solid([0.0; 4]),
            ),
            OutputElement::new(
                l_id,
                Rectangle::new(left_pill.loc, (0, 0).into()),
                Draw::Solid([0.0; 4]),
            ),
            OutputElement::new(
                v_id,
                Rectangle::new(veil_rect.loc, (0, 0).into()),
                Draw::Solid([0.0; 4]),
            ),
            OutputElement::new(card_id, win_rect, Draw::Solid([0.1, 0.2, 0.8, 1.0])),
            OutputElement::new(floor_id, win_rect, Draw::Solid([0.9, 0.9, 0.9, 1.0])),
        ];
        let mut panes = Panes::default();
        glaze_all(
            &mut renderer,
            (&Target::SDR, whole, scale),
            vec![
                intra_window_found(0, 4, right_pill, win_rect, scale),
                intra_window_found(1, 4, left_pill, win_rect, scale),
                make_veil(2, 4),
            ],
            ([0.0, 0.0, 0.0, 1.0], optics),
            None,
            &mut panes,
            &mut elements,
        );
        assert_eq!(
            panes.surfaces.len(),
            1,
            "fading top blur veil and floating toolbar pills must share one backdrop"
        );

        // An unrelated opaque element between the pills and the veil must block coalescing.
        let (r2, blocker_id, v2, c2, f2) = (Id::new(), Id::new(), Id::new(), Id::new(), Id::new());
        let mut blocked = vec![
            OutputElement::new(
                r2,
                Rectangle::new(right_pill.loc, (0, 0).into()),
                Draw::Solid([0.0; 4]),
            ),
            OutputElement::new(
                blocker_id,
                Rectangle::new((1060, 108).into(), (140, 40).into()),
                Draw::Solid([1.0, 0.0, 0.0, 1.0]),
            ),
            OutputElement::new(
                v2,
                Rectangle::new(veil_rect.loc, (0, 0).into()),
                Draw::Solid([0.0; 4]),
            ),
            OutputElement::new(c2, win_rect, Draw::Solid([0.1, 0.2, 0.8, 1.0])),
            OutputElement::new(f2, win_rect, Draw::Solid([0.9, 0.9, 0.9, 1.0])),
        ];
        let mut blocked_panes = Panes::default();
        glaze_all(
            &mut renderer,
            (&Target::SDR, whole, scale),
            vec![
                intra_window_found(0, 4, right_pill, win_rect, scale),
                make_veil(2, 4),
            ],
            ([0.0, 0.0, 0.0, 1.0], optics),
            None,
            &mut blocked_panes,
            &mut blocked,
        );
        assert_eq!(
            blocked_panes.surfaces.len(),
            2,
            "opaque element between toolbar pill and fading veil must block coalescing"
        );
    }

    fn docked_band_found(
        index: usize,
        behind_end: usize,
        band_rect: Rectangle<i32, Physical>,
        win_rect: Rectangle<i32, Physical>,
        scale: f64,
    ) -> Found {
        let mut found = intra_window_found(index, behind_end, band_rect, win_rect, scale);
        found.glass.contrast = Contrast::None;
        found.placed[0].fade = 0.0;
        found.placed[0].at_edge = [true; 4];
        found
    }

    fn pill_drop_shadow(rect: Rectangle<i32, Physical>) -> OutputElement {
        let params = box_shadow::Params {
            color: [0.0, 0.0, 0.0, 0.11],
            area: [100.0, 56.0],
            shape_origin: [10.0, 10.0],
            shape_size: [80.0, 36.0],
            shape_radii: [18.0; 4],
            cast_origin: [10.0, 12.0],
            cast_size: [80.0, 36.0],
            cast_radii: [18.0; 4],
            deviation: [4.0, 4.0],
            inset: 0.0,
        };
        OutputElement::new(
            Id::new(),
            grown(rect, 10),
            Draw::effect(
                &box_shadow::SHADER,
                &params,
                crate::scene::Input::Space {
                    src: Rectangle::from_size((1.0, 1.0).into()),
                    size: Size::from((1, 1)),
                },
            ),
        )
    }

    fn glass_marker(rect: Rectangle<i32, Physical>) -> OutputElement {
        OutputElement::new(
            Id::new(),
            Rectangle::new(rect.loc, (0, 0).into()),
            Draw::Solid([0.0; 4]),
        )
    }

    #[test]
    fn docked_header_band_and_shadowed_toolbar_pills_coalesce_into_one_backdrop() {
        let mut renderer = renderer::open_test_software();
        let whole = Rectangle::from_size((1600, 900).into());
        let win_rect = Rectangle::new((100, 100).into(), (1200, 700).into());
        let band_rect = Rectangle::new((100, 100).into(), (1200, 56).into());
        let hairline_rect = Rectangle::new((100, 155).into(), (1200, 1).into());
        let left_pill = Rectangle::new((120, 110).into(), (80, 36).into());
        let right_pill = Rectangle::new((1080, 110).into(), (100, 36).into());
        let mut elements = vec![
            pill_drop_shadow(right_pill),
            glass_marker(right_pill),
            pill_drop_shadow(left_pill),
            glass_marker(left_pill),
            OutputElement::new(Id::new(), hairline_rect, Draw::Solid([0.1, 0.1, 0.1, 0.12])),
            OutputElement::new(Id::new(), band_rect, Draw::Solid([0.07, 0.08, 0.09, 0.62])),
            glass_marker(band_rect),
            OutputElement::new(Id::new(), win_rect, Draw::Solid([0.1, 0.2, 0.8, 1.0])),
            OutputElement::new(Id::new(), win_rect, Draw::Solid([0.9, 0.9, 0.9, 1.0])),
        ];
        let mut panes = Panes::default();
        glaze_all(
            &mut renderer,
            (&Target::SDR, whole, 1.0),
            vec![
                intra_window_found(1, 8, right_pill, win_rect, 1.0),
                intra_window_found(3, 8, left_pill, win_rect, 1.0),
                docked_band_found(6, 8, band_rect, win_rect, 1.0),
            ],
            ([0.0, 0.0, 0.0, 1.0], GlassOptics::default()),
            None,
            &mut panes,
            &mut elements,
        );
        assert_eq!(
            panes.surfaces.len(),
            1,
            "docked header band, its translucent tint/hairline, and shadowed toolbar pills must share one backdrop"
        );
    }

    #[test]
    fn rounded_window_pictured_header_band_coalesces_with_toolbar_pills() {
        let mut renderer = renderer::open_test_software();
        let whole = Rectangle::from_size((1600, 900).into());
        let win_rect = Rectangle::new((100, 100).into(), (1200, 700).into());
        let band_rect = Rectangle::new((100, 100).into(), (1200, 98).into());
        let left_pill = Rectangle::new((120, 118).into(), (80, 62).into());
        let right_pill = Rectangle::new((1080, 118).into(), (100, 62).into());
        let corner_rect = Rectangle::new((1243, 100).into(), (57, 57).into());
        let top_strip = Rectangle::new((100, 100).into(), (1143, 57).into());
        let bottom_strip = Rectangle::new((100, 157).into(), (1200, 41).into());
        let hairline = Rectangle::new((100, 196).into(), (1200, 2).into());
        let tex = renderer::texture(&mut renderer, "corner", (57, 57)).expect("corner tex");
        let sampled = Sampled {
            image: tex,
            src: Rectangle::from_size((57.0, 57.0).into()),
            transform: Transform::Normal,
            content: None,
        };
        let corner_el = OutputElement::new(
            Id::new(),
            corner_rect,
            Draw::effect(
                &rounded_texture::SHADER,
                &rounded_texture::Params {
                    to_shape: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
                    shape_size: [1200.0, 700.0],
                    radii: [42.0; 4],
                    fade: [0.0; 4],
                },
                crate::scene::Input::Texture(sampled),
            ),
        );
        let mut elements = vec![
            glass_marker(right_pill),
            glass_marker(left_pill),
            OutputElement::new(Id::new(), hairline, Draw::Solid([0.1, 0.1, 0.1, 0.12])),
            OutputElement::new(
                Id::new(),
                bottom_strip,
                Draw::Solid([0.07, 0.08, 0.09, 0.62]),
            ),
            OutputElement::new(Id::new(), top_strip, Draw::Solid([0.07, 0.08, 0.09, 0.62])),
            corner_el,
            glass_marker(band_rect),
            OutputElement::new(Id::new(), win_rect, Draw::Solid([0.1, 0.2, 0.8, 1.0])),
            OutputElement::new(Id::new(), win_rect, Draw::Solid([0.9, 0.9, 0.9, 1.0])),
        ];
        let mut panes = Panes::default();
        glaze_all(
            &mut renderer,
            (&Target::SDR, whole, 1.0),
            vec![
                intra_window_found(0, 8, right_pill, win_rect, 1.0),
                intra_window_found(1, 8, left_pill, win_rect, 1.0),
                docked_band_found(6, 8, band_rect, win_rect, 1.0),
            ],
            ([0.0, 0.0, 0.0, 1.0], GlassOptics::default()),
            None,
            &mut panes,
            &mut elements,
        );
        assert_eq!(
            panes.surfaces.len(),
            1,
            "cut_to corner picture and translucent band strips must coalesce with toolbar pills into one backdrop"
        );
    }

    #[test]
    fn mid_band_translucent_widget_blocks_header_band_coalescing() {
        let mut renderer = renderer::open_test_software();
        let whole = Rectangle::from_size((1600, 900).into());
        let win_rect = Rectangle::new((100, 100).into(), (1200, 700).into());
        let band_rect = Rectangle::new((100, 100).into(), (1200, 56).into());
        let right_pill = Rectangle::new((1080, 110).into(), (100, 36).into());
        let mut blocked = vec![
            glass_marker(right_pill),
            OutputElement::new(
                Id::new(),
                Rectangle::new((1070, 108).into(), (120, 40).into()),
                Draw::Solid([0.5, 0.0, 0.0, 0.5]),
            ),
            glass_marker(band_rect),
            OutputElement::new(Id::new(), win_rect, Draw::Solid([0.1, 0.2, 0.8, 1.0])),
            OutputElement::new(Id::new(), win_rect, Draw::Solid([0.9, 0.9, 0.9, 1.0])),
        ];
        let mut blocked_panes = Panes::default();
        glaze_all(
            &mut renderer,
            (&Target::SDR, whole, 1.0),
            vec![
                intra_window_found(0, 4, right_pill, win_rect, 1.0),
                docked_band_found(2, 4, band_rect, win_rect, 1.0),
            ],
            ([0.0, 0.0, 0.0, 1.0], GlassOptics::default()),
            None,
            &mut blocked_panes,
            &mut blocked,
        );
        assert_eq!(
            blocked_panes.surfaces.len(),
            2,
            "unrelated translucent widget overlapping pill must block coalescing with header band"
        );
    }

    fn gradient_band_element(
        area: Rectangle<i32, Physical>,
        top: [f32; 4],
        bottom: [f32; 4],
    ) -> OutputElement {
        let params = rounded_rect::Params {
            color: top,
            bottom,
            direction: [0.0, 1.0],
            shape_size: [area.size.w as f32, area.size.h as f32],
            radii: [0.0; 4],
            hollow: 0.0,
            inset: [0.0; 4],
            inner_radii: [0.0; 4],
        };
        let mut el = OutputElement::new(
            Id::new(),
            area,
            Draw::effect(
                &rounded_rect::SHADER,
                &params,
                crate::scene::Input::Space {
                    src: Rectangle::from_size((1.0, 1.0).into()),
                    size: Size::from((1, 1)),
                },
            ),
        );
        if top[3] >= 1.0 && bottom[3] >= 1.0 {
            el.opaque = vec![area];
        }
        el
    }

    struct SidebarSearchIds {
        pill: Id,
        fade: Id,
        sb_glass: Id,
        sb_fill: Id,
        row: Id,
        floor: Id,
        wall: Id,
    }

    fn sidebar_search_frame(
        ids: &SidebarSearchIds,
        corner_el: &OutputElement,
        row_y: i32,
    ) -> (Vec<Found>, Vec<OutputElement>) {
        let whole = Rectangle::from_size((1600, 900).into());
        let win_rect = Rectangle::new((100, 100).into(), (1200, 700).into());
        let sidebar_rect = Rectangle::new((100, 100).into(), (300, 700).into());
        let fade_rect = Rectangle::new((100, 100).into(), (300, 44).into());
        let pill_rect = Rectangle::new((108, 108).into(), (284, 34).into());
        let top_strip = Rectangle::new((136, 100).into(), (264, 36).into());
        let bottom_strip = Rectangle::new((100, 136).into(), (300, 8).into());

        let marker = |id, loc| {
            let mut el = OutputElement::new(
                id,
                Rectangle::new(loc, (0, 0).into()),
                Draw::Solid([0.0; 4]),
            );
            el.clip = Some(sidebar_rect);
            el
        };
        let mut pill_found = intra_window_found(0, 8, pill_rect, sidebar_rect, 1.0);
        pill_found.within = Some(sidebar_rect);
        let mut fade_found = intra_window_found(4, 8, fade_rect, sidebar_rect, 1.0);
        fade_found.glass.contrast = Contrast::None;
        fade_found.placed[0].fade = 44.0;
        fade_found.placed[0].at_edge = [true; 4];
        fade_found.within = Some(sidebar_rect);
        let sb_found = Found {
            index: 7,
            behind: 9,
            behind_end: None,
            glass: Glass {
                shapes: Vec::new(),
                contrast: Contrast::None,
                frost: 4,
                bends: true,
            },
            placed: vec![Placed {
                rect: sidebar_rect.to_f64(),
                radii: [0.0; 4],
                opacity: 1.0,
                fade: 0.0,
                scale: 1.0,
                at_edge: [true; 4],
            }],
            room: None,
            within: Some(sidebar_rect),
            clip: None,
            app: true,
        };
        let elements = vec![
            marker(ids.pill, pill_rect.loc),
            gradient_band_element(
                bottom_strip,
                [0.15, 0.16, 0.18, 0.2],
                [0.15, 0.16, 0.18, 0.0],
            ),
            gradient_band_element(top_strip, [0.15, 0.16, 0.18, 0.94], [0.15, 0.16, 0.18, 0.2]),
            corner_el.clone(),
            marker(ids.fade, fade_rect.loc),
            OutputElement::new(
                ids.row,
                Rectangle::new((108, row_y).into(), (284, 36).into()),
                Draw::Solid([0.85, 0.85, 0.9, 1.0]),
            ),
            OutputElement::new(
                ids.sb_fill,
                sidebar_rect,
                Draw::Solid([0.16, 0.17, 0.19, 0.82]),
            ),
            marker(ids.sb_glass, sidebar_rect.loc),
            OutputElement::new(ids.floor, win_rect, Draw::Solid([0.12, 0.13, 0.15, 1.0])),
            OutputElement::new(ids.wall, whole, Draw::Solid([0.2, 0.4, 0.7, 1.0])),
        ];
        (vec![pill_found, fade_found, sb_found], elements)
    }

    #[test]
    fn sidebar_search_pill_and_gradient_top_fade_coalesce_without_invalidating_behind_window() {
        let mut renderer = renderer::open_test_software();
        let whole = Rectangle::from_size((1600, 900).into());
        let corner_tex = renderer::texture(&mut renderer, "sb-corner", (36, 36)).expect("corner");
        let corner_el = OutputElement::new(
            Id::new(),
            Rectangle::new((100, 100).into(), (36, 36).into()),
            Draw::effect(
                &rounded_texture::SHADER,
                &rounded_texture::Params {
                    to_shape: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
                    shape_size: [1200.0, 700.0],
                    radii: [24.0; 4],
                    fade: [0.0; 4],
                },
                crate::scene::Input::Texture(Sampled {
                    image: corner_tex,
                    src: Rectangle::from_size((36.0, 36.0).into()),
                    transform: Transform::Normal,
                    content: None,
                }),
            ),
        );
        let ids = SidebarSearchIds {
            pill: Id::new(),
            fade: Id::new(),
            sb_glass: Id::new(),
            sb_fill: Id::new(),
            row: Id::new(),
            floor: Id::new(),
            wall: Id::new(),
        };

        let mut panes = Panes::default();
        let (found1, mut elements1) = sidebar_search_frame(&ids, &corner_el, 118);
        glaze_all(
            &mut renderer,
            (&Target::SDR, whole, 1.0),
            found1,
            ([0.0, 0.0, 0.0, 1.0], GlassOptics::default()),
            None,
            &mut panes,
            &mut elements1,
        );
        assert_eq!(
            panes.surfaces.len(),
            2,
            "search pill + gradient top fade must share 1 intra-window backdrop alongside 1 behind_window sidebar backdrop"
        );
        let sb_history_1 = panes.surfaces[&ids.sb_glass].backdrop.history.count();
        let search_anchor = *panes
            .surfaces
            .keys()
            .find(|&&id| id != ids.sb_glass)
            .expect("coalesced search backdrop");
        assert!(panes.surfaces[&search_anchor].backdrop.area.size.h < 350);
        let search_history_1 = panes.surfaces[&search_anchor].backdrop.history.count();

        let (found2, mut elements2) = sidebar_search_frame(&ids, &corner_el, 110);
        glaze_all(
            &mut renderer,
            (&Target::SDR, whole, 1.0),
            found2,
            ([0.0, 0.0, 0.0, 1.0], GlassOptics::default()),
            None,
            &mut panes,
            &mut elements2,
        );
        assert_eq!(panes.surfaces.len(), 2);
        assert_eq!(
            panes.surfaces[&ids.sb_glass].backdrop.history.count(),
            sb_history_1,
            "scrolling sidebar rows must not re-blur the behind_window sidebar backdrop"
        );
        assert!(
            panes.surfaces[&search_anchor].backdrop.history.count() > search_history_1,
            "scrolling sidebar rows under search pill must update the shared search backdrop"
        );
    }

    #[test]
    fn opaque_rounded_rect_between_pill_and_fade_blocks_coalescing() {
        let mut renderer = renderer::open_test_software();
        let whole = Rectangle::from_size((1600, 900).into());
        let win_rect = Rectangle::new((100, 100).into(), (1200, 700).into());
        let fade_rect = Rectangle::new((100, 100).into(), (300, 44).into());
        let pill_rect = Rectangle::new((108, 108).into(), (284, 34).into());
        let mut blocked_elements = vec![
            glass_marker(pill_rect),
            gradient_band_element(fade_rect, [0.15, 0.16, 0.18, 1.0], [0.15, 0.16, 0.18, 1.0]),
            glass_marker(fade_rect),
            OutputElement::new(Id::new(), win_rect, Draw::Solid([0.1, 0.2, 0.8, 1.0])),
            OutputElement::new(Id::new(), win_rect, Draw::Solid([0.9, 0.9, 0.9, 1.0])),
        ];
        let mut fade_only = intra_window_found(2, 4, fade_rect, win_rect, 1.0);
        fade_only.glass.contrast = Contrast::None;
        fade_only.placed[0].fade = 44.0;
        fade_only.placed[0].at_edge = [true; 4];
        let mut blocked_panes = Panes::default();
        glaze_all(
            &mut renderer,
            (&Target::SDR, whole, 1.0),
            vec![
                intra_window_found(0, 4, pill_rect, win_rect, 1.0),
                fade_only,
            ],
            ([0.0, 0.0, 0.0, 1.0], GlassOptics::default()),
            None,
            &mut blocked_panes,
            &mut blocked_elements,
        );
        assert_eq!(
            blocked_panes.surfaces.len(),
            2,
            "opaque rounded_rect between pill and fade must block coalescing"
        );
    }

    fn layer_glass_found(
        index: usize,
        rect: Rectangle<i32, Physical>,
        surface: Rectangle<i32, Physical>,
        frost: u32,
        opacity: f32,
        scale: f64,
    ) -> Found {
        Found {
            index,
            behind: index + 1,
            behind_end: None,
            glass: Glass {
                shapes: Vec::new(),
                contrast: Contrast::Dark,
                frost,
                bends: true,
            },
            placed: vec![Placed {
                rect: rect.to_f64(),
                radii: [18.0; 4],
                opacity,
                fade: 0.0,
                scale,
                at_edge: [false; 4],
            }],
            room: None,
            within: Some(surface),
            clip: None,
            app: false,
        }
    }

    #[test]
    fn floating_dock_islands_and_stacked_banners_coalesce_on_layer_surfaces() {
        let mut renderer = renderer::open_test_software();
        let whole = Rectangle::from_size((2880, 1800).into());
        let scale = 2.0_f64;

        let mut count_backdrops = |surface: Rectangle<i32, Physical>,
                                   rects: &[Rectangle<i32, Physical>],
                                   frost: u32,
                                   fill_color: [f32; 4]| {
            let mut elements = Vec::new();
            let mut found = Vec::new();
            for &rect in rects.iter().rev() {
                let mut fill = OutputElement::new(Id::new(), rect, Draw::Solid(fill_color));
                fill.clip = Some(surface);
                elements.push(fill);
                let mut shadow = pill_drop_shadow(rect);
                shadow.clip = Some(surface);
                elements.push(shadow);
                let marker_index = elements.len();
                let mut marker = glass_marker(rect);
                marker.clip = Some(surface);
                elements.push(marker);
                found.push(layer_glass_found(
                    marker_index,
                    rect,
                    surface,
                    frost,
                    1.0,
                    scale,
                ));
            }
            elements.push(OutputElement::new(
                Id::new(),
                whole,
                Draw::Solid([0.1, 0.25, 0.45, 1.0]),
            ));
            let mut panes = Panes::default();
            glaze_all(
                &mut renderer,
                (&Target::SDR, whole, scale),
                found,
                ([0.0, 0.0, 0.0, 1.0], GlassOptics::default()),
                None,
                &mut panes,
                &mut elements,
            );
            panes.surfaces.len()
        };

        // Floating-island dock: 3 adjacent Tier::Bar (frost=3) islands on one layer surface.
        let dock_backdrops = count_backdrops(
            Rectangle::new((600, 1620).into(), (1680, 160).into()),
            &[
                Rectangle::new((760, 1650).into(), (520, 108).into()),
                Rectangle::new((1304, 1650).into(), (320, 108).into()),
                Rectangle::new((1648, 1650).into(), (240, 108).into()),
            ],
            3,
            [0.05, 0.05, 0.08, 0.12],
        );
        assert_eq!(
            dock_backdrops, 1,
            "floating dock islands on one layer surface must share 1 Backdrop"
        );

        // Stacked notification banners: 3 Tier::Card (frost=4) cards with 16 px (8 logical px) gaps.
        let banner_backdrops = count_backdrops(
            Rectangle::new((2100, 64).into(), (760, 680).into()),
            &[
                Rectangle::new((2120, 80).into(), (720, 160).into()),
                Rectangle::new((2120, 256).into(), (720, 160).into()),
                Rectangle::new((2120, 432).into(), (720, 160).into()),
            ],
            4,
            [0.08, 0.08, 0.12, 0.14],
        );
        assert_eq!(
            banner_backdrops, 1,
            "stacked notification banners on one layer surface must share 1 Backdrop"
        );
    }

    #[test]
    fn distant_floating_bar_islands_and_separate_layer_surfaces_stay_isolated() {
        let mut renderer = renderer::open_test_software();
        let whole = Rectangle::from_size((2880, 1800).into());
        let bar_surface = Rectangle::new((0, 0).into(), (2880, 80).into());
        let other_surface = Rectangle::new((0, 0).into(), (2880, 120).into());
        let scale = 2.0_f64;

        let rects = [
            (
                Rectangle::new((16, 12).into(), (180, 56).into()),
                bar_surface,
            ),
            (
                Rectangle::new((212, 12).into(), (160, 56).into()),
                bar_surface,
            ),
            (
                Rectangle::new((2620, 12).into(), (240, 56).into()),
                bar_surface,
            ),
            (
                Rectangle::new((388, 12).into(), (160, 56).into()),
                other_surface,
            ),
        ];
        let mut elements = Vec::new();
        let mut found = Vec::new();
        for &(rect, surface) in rects.iter().rev() {
            let marker_index = elements.len();
            let mut marker = glass_marker(rect);
            marker.clip = Some(surface);
            elements.push(marker);
            found.push(layer_glass_found(
                marker_index,
                rect,
                surface,
                3,
                1.0,
                scale,
            ));
        }
        elements.push(OutputElement::new(
            Id::new(),
            whole,
            Draw::Solid([0.1, 0.25, 0.45, 1.0]),
        ));
        let mut panes = Panes::default();
        glaze_all(
            &mut renderer,
            (&Target::SDR, whole, scale),
            found,
            ([0.0, 0.0, 0.0, 1.0], GlassOptics::default()),
            None,
            &mut panes,
            &mut elements,
        );
        assert_eq!(
            panes.surfaces.len(),
            3,
            "adjacent bar islands coalesce (1), distant right island stays separate (2), distinct surface clip stays separate (3)"
        );
    }

    #[test]
    fn multi_member_fading_layer_cluster_skips_behind_culling_while_single_member_keeps_it() {
        let mut renderer = renderer::open_test_software();
        let whole = Rectangle::from_size((1600, 900).into());
        let surface = Rectangle::new((100, 100).into(), (700, 200).into());
        let left = Rectangle::new((120, 120).into(), (260, 140).into());
        let right = Rectangle::new((400, 120).into(), (260, 140).into());

        let mut single_els = vec![
            {
                let mut m = glass_marker(left);
                m.clip = Some(surface);
                m
            },
            OutputElement::new(Id::new(), whole, Draw::Solid([0.2, 0.3, 0.4, 1.0])),
        ];
        let mut single_panes = Panes::default();
        glaze_all(
            &mut renderer,
            (&Target::SDR, whole, 1.0),
            vec![layer_glass_found(0, left, surface, 3, 0.5, 1.0)],
            ([0.0, 0.0, 0.0, 1.0], GlassOptics::default()),
            None,
            &mut single_panes,
            &mut single_els,
        );
        assert!(
            single_els
                .iter()
                .any(|el| matches!(el.draw, Draw::Texture(_)) && !el.opaque.is_empty()),
            "single fading layer pane should keep opaque sharp_behind culling"
        );

        let mut multi_els = vec![
            {
                let mut m = glass_marker(right);
                m.clip = Some(surface);
                m
            },
            {
                let mut m = glass_marker(left);
                m.clip = Some(surface);
                m
            },
            OutputElement::new(Id::new(), whole, Draw::Solid([0.2, 0.3, 0.4, 1.0])),
        ];
        let mut multi_panes = Panes::default();
        glaze_all(
            &mut renderer,
            (&Target::SDR, whole, 1.0),
            vec![
                layer_glass_found(0, right, surface, 3, 0.5, 1.0),
                layer_glass_found(1, left, surface, 3, 0.5, 1.0),
            ],
            ([0.0, 0.0, 0.0, 1.0], GlassOptics::default()),
            None,
            &mut multi_panes,
            &mut multi_els,
        );
        assert_eq!(multi_panes.surfaces.len(), 1);
        assert!(
            multi_els
                .iter()
                .all(|el| !matches!(el.draw, Draw::Texture(_))),
            "multi-member fading behind_end=None cluster must not emit opaque sharp_behind over sibling shadows"
        );
    }

    #[test]
    fn shell_and_app_optics_apply_independently_and_never_coalesce() {
        let mut renderer = renderer::open_test_software();
        let whole = Rectangle::from_size((1600, 900).into());
        let surface = Rectangle::new((100, 100).into(), (600, 200).into());
        let shell_rect = Rectangle::new((120, 120).into(), (200, 120).into());
        let app_rect = Rectangle::new((340, 120).into(), (200, 120).into());
        let shell_id = Id::new();
        let app_id = Id::new();
        let optics = GlassOptics {
            shell: Optics {
                clarity: 0.0,
                refraction: 0.2,
                bend: Bend::Inward,
            },
            app: Optics {
                clarity: 1.0,
                refraction: 0.9,
                bend: Bend::Inward,
            },
        };
        let mut elements = vec![
            {
                let mut m = OutputElement::new(
                    app_id,
                    Rectangle::new(app_rect.loc, (0, 0).into()),
                    Draw::Solid([0.0; 4]),
                );
                m.clip = Some(surface);
                m
            },
            {
                let mut m = OutputElement::new(
                    shell_id,
                    Rectangle::new(shell_rect.loc, (0, 0).into()),
                    Draw::Solid([0.0; 4]),
                );
                m.clip = Some(surface);
                m
            },
            OutputElement::new(Id::new(), whole, Draw::Solid([0.2, 0.3, 0.5, 1.0])),
        ];
        let mut app_found = layer_glass_found(0, app_rect, surface, 3, 1.0, 1.0);
        app_found.app = true;
        let shell_found = layer_glass_found(1, shell_rect, surface, 3, 1.0, 1.0);
        let mut panes = Panes::default();
        glaze_all(
            &mut renderer,
            (&Target::SDR, whole, 1.0),
            vec![app_found, shell_found],
            ([0.0, 0.0, 0.0, 1.0], optics),
            None,
            &mut panes,
            &mut elements,
        );
        assert_eq!(
            panes.surfaces.len(),
            2,
            "shell and app panes must never coalesce into one backdrop"
        );
        let shell_blur = (
            panes.surfaces[&shell_id].backdrop.halvings,
            panes.surfaces[&shell_id].backdrop.spread,
        );
        let app_blur = (
            panes.surfaces[&app_id].backdrop.halvings,
            panes.surfaces[&app_id].backdrop.spread,
        );
        assert_eq!(shell_blur, thinned(3, 0.0, 1.0));
        assert_eq!(app_blur, thinned(3, 1.0, 1.0));
        assert_ne!(shell_blur, app_blur);
    }
}
