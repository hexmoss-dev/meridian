//! Glass: what is behind a surface's glass is drawn again on its own, as
//! far out as the blur reaches, blurred, and shown under the surface cut to
//! each shape it asked for. The overview's blurred wallpaper goes through
//! the same blur.

pub(super) use meridian_renderer::glass::chain;
use meridian_renderer::glass::{SLACK, backdrop, evened, gauge, grown, pane, reach, thinned};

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
    renderer::{self, programs::glass},
    scene::{self, Content, Draw, History, Id, Sampled, View},
};

const SPARE_FOR: Duration = Duration::from_secs(30);
pub(super) const WALLPAPER_FROST: u32 = 5;

/// What an output keeps of the glass on it from frame to frame, by the
/// element of the surface it is under.
#[derive(Debug, Default)]
pub struct Panes {
    surfaces: HashMap<Id, Glazed>,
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
            // overview, takes its backdrop along while it is large enough.
            if let Some(area) = moved_over(backdrop.area.size, needed, whole) {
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
            backdrop,
            ids: Vec::new(),
            insides: Vec::new(),
            behinds: Vec::new(),
            baked: Vec::new(),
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
    evened(area, 1 << halvings, whole)
}

fn moved_over(
    size: Size<i32, Physical>,
    needed: Rectangle<i32, Physical>,
    whole: Rectangle<i32, Physical>,
) -> Option<Rectangle<i32, Physical>> {
    if size.w < needed.size.w
        || size.h < needed.size.h
        || size.w > whole.size.w
        || size.h > whole.size.h
    {
        return None;
    }
    let span = |start: i32, length: i32, wanted: i32, low: i32, room: i32| {
        (start - (wanted - length) / 2).clamp(low, low + room - wanted)
    };
    let x = span(
        needed.loc.x,
        needed.size.w,
        size.w,
        whole.loc.x,
        whole.size.w,
    );
    let y = span(
        needed.loc.y,
        needed.size.h,
        size.h,
        whole.loc.y,
        whole.size.h,
    );
    let area = Rectangle::new((x, y).into(), size);
    area.contains_rect(needed).then_some(area)
}

fn pixels(area: Rectangle<i32, Physical>) -> i64 {
    i64::from(area.size.w) * i64::from(area.size.h)
}

#[derive(Debug)]
struct Glazed {
    backdrop: Backdrop,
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
    backdrop_area: Rectangle<i32, Physical>,
    blur_count: u64,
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
        backdrop_area: Rectangle<i32, Physical>,
        blur_count: u64,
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
            backdrop_area,
            blur_count,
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

struct Found {
    index: usize,
    behind: usize,
    behind_end: Option<usize>,
    glass: Glass,
    placed: Vec<Placed>,
    room: Option<Rectangle<i32, Physical>>,
    within: Option<Rectangle<i32, Physical>>,
    clip: Option<(Rectangle<f64, Physical>, [f64; 4])>,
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
    clear: [f32; 4],
    optics: Optics,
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
                .flat_map(|surface| find_in_canvas(surface, elements)),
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
                .flat_map(|surface| find_in_canvas(surface, elements)),
        )
        .collect();
    glaze_all(
        renderer,
        (target, Rectangle::from_size(size), scale),
        found,
        ([0.0; 4], optics),
        None,
        &mut Panes::default(),
        elements,
    );
}

fn glaze_all(
    renderer: &mut Renderer,
    (target, whole, scale): (&Target, Rectangle<i32, Physical>, f64),
    mut found: Vec<Found>,
    (clear, optics): ([f32; 4], Optics),
    loupe_view: Option<View>,
    panes: &mut Panes,
    elements: &mut Vec<OutputElement>,
) {
    found.sort_by_key(|found| std::cmp::Reverse(found.index));
    let now = Instant::now();
    let gone: Vec<Id> = panes
        .surfaces
        .keys()
        .filter(|key| !found.iter().any(|found| elements[found.index].id == **key))
        .copied()
        .collect();
    for key in gone {
        if let Some(glazed) = panes.surfaces.remove(&key) {
            panes.keep(glazed.backdrop, now);
        }
    }
    panes.let_go_of_spare(now);
    let visible_source = loupe_view.and_then(|view| view.to_source_rect(whole, whole.size));

    let mut found = VecDeque::from(found);
    while let Some(next) = found.pop_front() {
        let index = next.index;
        let added = glaze(
            renderer,
            (target, whole, scale),
            clear,
            optics,
            visible_source,
            panes,
            elements,
            next,
        );
        // The panes went in under it: what is behind glass above that
        // reached past it starts that much further down.
        for above in &mut found {
            if above.behind > index {
                above.behind += added;
            }
            if let Some(end) = &mut above.behind_end
                && *end > index
            {
                *end += added;
            }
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

#[expect(
    clippy::too_many_arguments,
    reason = "renders glass backdrop and pane elements with optional loupe viewport culling"
)]
fn glaze(
    renderer: &mut Renderer,
    (target, whole, scale): (&Target, Rectangle<i32, Physical>, f64),
    clear: [f32; 4],
    optics: Optics,
    visible_source: Option<Rectangle<i32, Physical>>,
    panes: &mut Panes,
    elements: &mut Vec<OutputElement>,
    Found {
        index,
        behind,
        behind_end,
        glass,
        placed,
        room,
        within,
        clip: window_clip,
    }: Found,
) -> usize {
    // A window's glass blurs only what is within the window, and glass in
    // a group that cuts what is in it only what is within the cut: what is
    // round them is not behind it, and the blur runs on at their edges as
    // it is there.
    let whole = within
        .and_then(|within| within.intersection(whole))
        .unwrap_or(whole);
    let key = elements[index].id;
    // Cut as its surface is, as while its workspace slides.
    let clip = elements[index].clip;
    let bound = |element: OutputElement| match clip {
        Some(clip) => element.clipped(clip),
        None => element,
    };
    let refraction = if glass.bends {
        optics.refraction as f32
    } else {
        0.0
    };
    let rimmed = glass.bends && (glass.contrast != Contrast::None || glass.frost == 0);
    let (halvings, spread) = thinned(glass.frost, optics.clarity, scale);
    let Some(needed) = needed_area(
        &placed,
        room,
        reach(halvings, spread),
        (refraction, optics.bend),
        whole,
    ) else {
        return 0;
    };
    if visible_source.is_some_and(|visible| !needed.overlaps(visible)) {
        return 0;
    }
    if renderer.device_lost() {
        return 0;
    }
    if let Err(error) = panes.fit(
        renderer,
        key,
        needed,
        whole,
        (halvings, spread),
        backdrop_fourcc(target),
    ) {
        if !error.is_device_lost() {
            tracing::warn!("cannot draw glass: {error}");
        }
        return 0;
    }
    let Some(glazed) = panes.surfaces.get_mut(&key) else {
        return 0;
    };
    let below = behind_end.map_or(&elements[behind..], |end| &elements[behind..end]);
    let backdrop_clear = if behind_end.is_some() {
        [0.0; 4]
    } else {
        clear
    };
    let window_clip = WindowClip {
        clip: window_clip,
        normalize_alpha: behind_end.is_some(),
    };
    if let Err(error) = glazed
        .backdrop
        .update(renderer, below, needed, backdrop_clear)
    {
        if !error.is_device_lost() {
            tracing::warn!("cannot blur what is behind glass: {error}");
        }
        return 0;
    }
    let slots = placed.len();
    glazed.ids.resize_with(slots.max(glazed.ids.len()), Id::new);
    glazed
        .insides
        .resize_with(slots.max(glazed.insides.len()), Id::new);
    glazed
        .behinds
        .resize_with(slots.max(glazed.behinds.len()), Id::new);
    // Topmost first, and a shape added later is over those before it.
    let can_cull_behind = slots == 1
        && behind == index + 1
        && behind_end.is_none()
        && clear[3] >= 1.0
        && *target == Target::SDR;
    let built = build_glazed_elements(
        renderer,
        glazed,
        &placed,
        &glass,
        (optics, refraction, rimmed),
        window_clip,
        (target, whole, visible_source.is_some()),
        can_cull_behind,
    );
    let panes: Vec<OutputElement> = built.into_iter().map(bound).collect();
    let added = panes.len();
    elements.splice(index + 1..=index, panes);
    added
}

#[expect(
    clippy::too_many_arguments,
    reason = "selects baked or live shader glass elements for one surface"
)]
fn build_glazed_elements(
    renderer: &mut Renderer,
    glazed: &mut Glazed,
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
        glazed.baked.clear();
    }
    pane_elements(
        glazed,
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
        .zip(glazed.ids.iter().zip(&glazed.insides).zip(&glazed.behinds))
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
            .elements_for(target)
        })
        .collect()
}

/// Bakes each glass shape at 1x resolution into a cached texture so magnified
/// views sample a plain texture instead of running the refraction shader per
/// magnified screen fragment.
fn baked_pane_elements(
    renderer: &mut Renderer,
    glazed: &mut Glazed,
    placed: &[Placed],
    glass: &Glass,
    (optics, refraction, rimmed): (Optics, f32, bool),
    window_clip: WindowClip,
    (target, whole): (&Target, Rectangle<i32, Physical>),
) -> Option<Vec<OutputElement>> {
    let fourcc = backdrop_fourcc(target);
    let blur_count = glazed.backdrop.history.count();
    let backdrop_area = glazed.backdrop.area;
    let simple_corners = renderer.simple_corners;
    glazed.baked.resize_with(placed.len(), || None);
    let mut elements = Vec::with_capacity(placed.len());
    for (slot_idx, shape) in placed.iter().enumerate().rev() {
        let Some(area) = (shape.opacity > 0.0)
            .then(|| shape.extent().to_i32_up().intersection(whole))
            .flatten()
        else {
            glazed.baked[slot_idx] = None;
            continue;
        };
        let key = BakeKey::of(
            area,
            backdrop_area,
            blur_count,
            fourcc,
            shape,
            glass,
            (optics, refraction, rimmed),
            window_clip,
            target,
            simple_corners,
        );
        if glazed.baked[slot_idx]
            .as_ref()
            .is_none_or(|cached| cached.key != key)
            && let Err(error) = bake_pane_slot(
                renderer,
                glazed,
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
            glazed.baked[slot_idx] = None;
            return None;
        }
        if let Some(baked) = &glazed.baked[slot_idx] {
            elements.push(baked_element(glazed.ids[slot_idx], baked));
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
    glazed: &mut Glazed,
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
        (glazed.ids[slot_idx], glazed.insides[slot_idx]),
        *shape,
        glass,
        (optics, refraction, rimmed),
        window_clip,
        target.white(),
        None,
    )
    .elements_for(target);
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
    let reused = glazed.baked[slot_idx].take().filter(|cached| {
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
    glazed.baked[slot_idx] = Some(BakedPane {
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

fn find_in_canvas(surface: &WlSurface, elements: &[OutputElement]) -> Vec<Found> {
    let at = |id: Id| elements.iter().position(|element| element.id == id);
    with_states(surface, |states| {
        with_canvas(states, |canvas| {
            canvas
                .model
                .glass
                .iter()
                .filter_map(|pane| {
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
                            opacity: pane.placed.opacity * elements[index].alpha,
                            ..pane.placed
                        }],
                        room: None,
                        within,
                        clip: pane.clip,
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
            let area = moved_over(size, needed, whole).expect("room for it");
            assert_eq!(area.size, size);
            assert!(area.contains_rect(needed), "{area:?} {needed:?}");
            assert!(whole.contains_rect(area), "{area:?}");
        }
        let larger = Rectangle::new((0, 0).into(), (401, 200).into());
        assert_eq!(moved_over(size, larger, whole), None);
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
            ([0.0, 0.0, 0.0, 1.0], Optics::default()),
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
            ([0.0, 0.0, 0.0, 1.0], Optics::default()),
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
            ([0.0, 0.0, 0.0, 1.0], Optics::default()),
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
        let optics = Optics::default();
        let scale = 1.75_f64;

        let pill_id = Id::new();
        let bg_id = Id::new();
        let mut panes = Panes::default();
        let mut elements = vec![
            OutputElement::new(
                pill_id,
                Rectangle::new((1500, 305).into(), (260, 77).into()),
                Draw::Solid([0.0; 4]),
            ),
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
                    rect: Rectangle::new((1500.0, 305.0).into(), (260.0, 77.0).into()),
                    radii: [38.5; 4],
                    opacity: 1.0,
                    fade: 0.0,
                    scale,
                    at_edge: [false; 4],
                }],
                room: None,
                within: Some(win_rect),
                clip: None,
            }],
            ([0.0, 0.0, 0.0, 1.0], optics),
            None,
            &mut panes,
            &mut elements,
        );
        let pill_area = panes.surfaces[&pill_id].backdrop.area;
        assert!(
            pill_area.size.w <= 400 && pill_area.size.h <= 176,
            "floating inward-bent pill backdrop should omit inward bend_reach and initial SLACK: got {:?}",
            pill_area.size
        );

        let header_id = Id::new();
        let mut header_panes = Panes::default();
        let mut header_elements = vec![
            OutputElement::new(
                header_id,
                Rectangle::new((965, 287).into(), (1350, 105).into()),
                Draw::Solid([0.0; 4]),
            ),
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
                    rect: Rectangle::new((965.0, 287.0).into(), (1350.0, 105.0).into()),
                    radii: [0.0; 4],
                    opacity: 1.0,
                    fade: 0.0,
                    scale,
                    at_edge: [true, true, false, true],
                }],
                room: None,
                within: Some(page_rect),
                clip: None,
            }],
            ([0.0, 0.0, 0.0, 1.0], optics),
            None,
            &mut header_panes,
            &mut header_elements,
        );
        let header_area = header_panes.surfaces[&header_id].backdrop.area;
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
        let optics = Optics::default();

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
        let optics = Optics::default();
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
        let bake_count_1 = panes.surfaces[&dock_id].baked[0]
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
        let bake_count_2 = panes.surfaces[&dock_id].baked[0]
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
            panes.surfaces[&dock_id].baked.is_empty(),
            "returning to 1.0x must release cached baked glass textures"
        );
        assert!(
            elements
                .iter()
                .any(|el| matches!(el.draw, Draw::Effect { .. })),
            "1.0x rendering restores direct glass shader elements"
        );
    }
}
