//! What an output shows, as scene elements, topmost first.

pub mod glass;
pub mod lamp;
pub mod loupe;
pub mod shadow;
pub mod snapshot;
pub mod stream;
pub mod titlebar;
pub mod wallpaper;

pub use meridian_renderer::{OutputElement, canvas, face, icon, raster, rounded, target, text};

use std::{ops::Range, time::Instant};

use meridian_vulkan::{Renderer, Texture};
use wayland_server::{Resource, protocol::wl_surface::WlSurface};

use self::{
    rounded::{Radii, RoundedRect, rounded_surface, shaped},
    shadow::{Cast, Shadows, SliceIds},
    target::Target,
    titlebar::ICON_SIZE,
    wallpaper::Uploaded,
};
use crate::{
    animation::Pose,
    color::{Conversion, management::SurfaceColor},
    compositor::{TraversalAction, client_scale_of, from_client_rect, with_surface_tree_downward},
    cursor::{self, Cursor},
    curtain::Curtain,
    geometry::{Logical, Physical, Point, Rectangle, Scale, Size, Transform},
    glass::CardGlass,
    idle_dim::IdleDim,
    layers::{BELOW, Layer, LayerSurface, layer_geometry, map_of, stacked, top_menu_open},
    lock::Locked,
    on_screen_keyboard,
    outputs::Output,
    overview::{self, CardShown, Overview, WorkspaceThumbnail},
    performance,
    scene::{self, Draw, Element, Id, Pixels, Sampled},
    sensors::rotation,
    settings::{Look, WindowBorder},
    shell::output_area,
    snap_layouts::{self, SnapLayouts},
    state::{Closing, DragIcon, Leaving, Shell},
    switcher::{self, Switcher},
    theme_fade::{self, ThemeFade},
    tiling::Snapping,
    titlebar::SYMBOL,
    typeset::{Text, Typesetter},
    window::{CORNER_RADIUS, Window, WindowId},
    workspaces::{Row, SCRATCHPAD, WorkspaceId},
    xdg::{Popup, popups_of},
};

const DIM: f32 = 0.3;
const SNAP_PREVIEW: f32 = 0.35;
const EVERYWHERE: i32 = 1 << 28;

/// What drawing windows takes besides the renderer: what is kept on the
/// GPU from frame to frame.
#[derive(Debug, Default)]
pub struct Assets {
    pub shadows: Shadows,
    pub wallpaper: Uploaded,
    pub glyphs: text::Glyphs,
    /// The icons canvases draw.
    pub theme_icons: icon::Icons,
    /// What glyphs and shapes are rasterized with.
    pub raster: std::cell::RefCell<raster::Rasterizer>,
}

#[derive(Debug, Clone, Copy)]
struct Place {
    origin: Point<i32, Logical>,
    scale: Scale<f64>,
    area: Option<Rectangle<i32, Physical>>,
}

impl Place {
    fn of(output: &Output) -> Self {
        Self {
            origin: output.current_location(),
            scale: Scale::from(output.current_scale()),
            area: output.current_mode().map(|mode| {
                Rectangle::from_size(output.current_transform().transform_size(mode.size))
            }),
        }
    }

    fn physical(&self, point: Point<f64, Logical>) -> Point<f64, Physical> {
        (point - self.origin.to_f64()).to_physical(self.scale)
    }

    fn physical_rect(&self, rect: Rectangle<f64, Logical>) -> Rectangle<f64, Physical> {
        Rectangle::new(self.physical(rect.loc), rect.size.to_physical(self.scale))
    }

    fn output_size(&self, output: &Output) -> Size<i32, Physical> {
        self.area.map_or_else(
            || {
                output_area(output)
                    .size
                    .to_physical_precise_round(self.scale)
            },
            |area| area.size,
        )
    }
}

/// The pixels a rectangle covers, each edge rounded to the nearest: two
/// rectangles that meet still do once both are.
pub fn edges(rect: Rectangle<f64, Physical>) -> Rectangle<i32, Physical> {
    let loc = rect.loc.to_i32_round();
    let end = (rect.loc + rect.size.to_point()).to_i32_round();
    Rectangle::new(loc, (end - loc).to_size())
}

/// All of a texture, as it is.
pub fn whole(texture: &Texture) -> Sampled<Texture> {
    let (width, height) = texture.size();
    Sampled {
        image: texture.clone(),
        src: Rectangle::from_size((f64::from(width), f64::from(height)).into()),
        transform: Transform::Normal,
        content: None,
    }
}

/// What an output shows, topmost first: which of it is the cursor, where
/// the wallpaper starts, and where each window drawn starts.
#[derive(Debug, Default)]
pub struct Painted {
    pub elements: Vec<OutputElement>,
    pub cursor: Range<usize>,
    pub wallpaper: usize,
}

impl Painted {
    /// The elements but the cursor's.
    pub fn without_cursor(&self) -> Vec<OutputElement> {
        let len = self.elements.len();
        let start = self.cursor.start.min(len);
        let end = self.cursor.end.clamp(start, len);
        let mut elements = self.elements[..start].to_vec();
        elements.extend_from_slice(&self.elements[end..]);
        elements
    }

    /// Takes the elements, clearing the cursor and wallpaper ranges.
    pub fn take_elements(&mut self) -> Vec<OutputElement> {
        self.cursor = 0..0;
        self.wallpaper = 0;
        std::mem::take(&mut self.elements)
    }
}

/// The ids a card Meridian draws itself is drawn by: its fill, which its
/// glass goes under, its rim, and its shadow.
#[derive(Debug)]
pub struct CardIds {
    pub fill: Id,
    pub rim: Id,
    pub shadow: SliceIds,
}

impl CardIds {
    pub fn new() -> Self {
        Self {
            fill: Id::new(),
            rim: Id::new(),
            shadow: std::array::from_fn(|_| Id::new()),
        }
    }
}

impl Default for CardIds {
    fn default() -> Self {
        Self::new()
    }
}

/// What an output shows, the cursor too when `cursor`.
#[expect(
    clippy::too_many_arguments,
    reason = "the renderer, the output, what it shows and what it is drawn in"
)]
pub fn output_elements(
    renderer: &mut Renderer,
    assets: &Assets,
    output: &Output,
    target: &Target,
    shell: &mut Shell,
    now: Instant,
    cursor: bool,
    blackout: Option<&[WindowId]>,
) -> Painted {
    let dimmed: Vec<f32> = shell
        .windows
        .iter()
        .map(|window| window.dimmed.value(now) as f32)
        .collect();
    let place = Place::of(output);
    assets.glyphs.prepare(shell.desktop.look.hinting);
    assets.theme_icons.prepare(&shell.desktop.look.icon_theme);
    renderer.simple_corners = shell.desktop.look.simple_corners;
    let mut painter = Painter::new(
        renderer,
        assets,
        (&shell.desktop.look, &shell.typesetter),
        target,
        place,
        now,
    );
    painter.corner_scale = shell.corner_scale(now);
    painter.live_corner_scale = shell.live_corner_scale(now);
    painter.blackout = blackout;
    painter.curtain(output, shell.curtain.as_ref());
    painter.idle_dim(output, shell.idle_dim.as_ref());
    let cursor_start = painter.elements.len();
    if cursor {
        let (image, at) = cursor_for_output(shell, output);
        painter.cursor_with(&shell.cursor, &image, at);
    }
    let cursor = cursor_start..painter.elements.len();
    painter.performance(
        output,
        shell.performance.panel.as_ref(),
        shell.desktop.glass,
    );
    painter.theme_fade(output, shell.theme_fade.as_ref());
    let shows_session = shell.stream_display.as_ref() == Some(output);
    let lock = shell
        .locked
        .as_ref()
        .filter(|locked| !(locked.monitors_only() && shows_session));
    if lock.is_some() {
        painter.keyboard_over_lock(output, shell);
    }
    if painter.lock(output, lock) {
        return Painted {
            wallpaper: painter.elements.len(),
            elements: painter.finished(),
            cursor,
        };
    }
    let mut under_glass = painter.paint_overlays(output, shell);
    let bounds = shell
        .outputs
        .iter()
        .map(output_area)
        .reduce(Rectangle::merge)
        .unwrap_or_default();
    painter.paint_windows(
        output,
        SceneWindows {
            windows: &mut shell.windows,
            leaving: &shell.leaving,
            closing: &shell.closing,
            workspaces: &shell.workspaces,
            streams: &shell.streams,
            snapping: shell.snapping.as_ref(),
            overview: shell.overview.as_ref(),
            scratchpad_pane: &shell.scratchpad.pane,
            glass: shell.desktop.glass,
        },
        dimmed,
        &mut under_glass,
    );
    painter.paint_overview_backdrop(output, shell, bounds);
    // In the overview they are in the cards, which shrink with them.
    if shell
        .overview
        .as_ref()
        .is_none_or(|overview| overview.cards(output, now).is_empty())
    {
        painter.layers(output, &BELOW, shell);
    }
    let wallpaper = painter.elements.len();
    painter.wallpaper(output, shell, bounds);
    Painted {
        elements: painter.finished(),
        cursor,
        wallpaper,
    }
}

impl Painter<'_> {
    fn leaving_over(&mut self, leaving: &[Leaving], window: Option<WindowId>) {
        let kept_out = self
            .blackout
            .is_some_and(|out| window.is_some_and(|over| out.contains(&over)));
        if kept_out {
            return;
        }
        for leaving in leaving
            .iter()
            .rev()
            .filter(|leaving| leaving.over == window)
        {
            let pose = leaving.motion.pose(self.now, leaving.snapshot.pose());
            let element = leaving.snapshot.element(self.place, pose);
            self.picture(element);
        }
    }

    fn closings_under(
        &mut self,
        gone: &[Closing],
        windows_ids: &[WindowId],
        above: Option<WindowId>,
    ) {
        let stays = |closing: &&Closing| match closing.under {
            Some(id) if windows_ids.contains(&id) => Some(id) == above,
            _ => above.is_none(),
        };
        let blackout = self.blackout.is_some();
        let shown = |closing: &&Closing| !blackout || !closing.kept_out;
        for closing in gone.iter().rev().filter(stays).filter(shown) {
            let pose = closing.motion.pose(self.now, closing.snapshot.pose());
            let element = closing.snapshot.element(self.place, pose);
            self.picture(element);
        }
    }

    fn paint_overlays(&mut self, output: &Output, shell: &Shell) -> Vec<OutputElement> {
        if let Some(icon) = &shell.drag_icon {
            self.drag_icon(icon, shell.drag_finger.map_or(shell.pointer, |(_, at)| at));
        }
        for placed in shell.method_popups() {
            self.method_popup(&placed.popup.surface, placed.place.loc);
        }
        if shell.overview.is_none() {
            for menu in shell.x11_menus.iter().rev() {
                if let Some(surface) = menu.wl_surface() {
                    self.method_popup(&surface, menu.last_configure().loc);
                }
            }
        }
        // A window's menu goes right over it, under what is over the window.
        self.leaving_over(&shell.leaving, None);
        for switcher in [&shell.switcher, &shell.switcher_leaving] {
            self.switcher(output, switcher.as_ref(), shell.desktop.glass);
        }
        for layouts in [&shell.snap_layouts, &shell.snap_layouts_leaving] {
            self.snap_layouts(output, layouts.as_ref(), shell.desktop.glass);
        }
        if shell.desktop_shows(output) {
            self.desktop_menus(output, shell);
        }
        self.rotate_button(output, shell);
        let above = shell.layers_above(output);
        if above.contains(&Layer::Overlay) {
            self.layers(output, &[Layer::Overlay], shell);
        }
        if above.contains(&Layer::Top) {
            self.layers_parts(output, &[Layer::Top], shell, LayerParts::PopupsOnly);
        }
        if shell.overview.is_none() {
            self.window_menus(output, shell);
        }
        if above.contains(&Layer::Top) {
            self.layers_parts(output, &[Layer::Top], shell, LayerParts::SurfacesOnly);
        }
        // Under the scratchpad's glass, out of reach while it is called up.
        let before = self.elements.len();
        self.layers(output, shell.layers_under_scratchpad(output), shell);
        self.elements.drain(before..).collect()
    }

    fn paint_window_entry(
        &mut self,
        output: &Output,
        (window, dimmed): (&mut Window, f32),
        (workspaces, streams, overview): (
            &crate::workspaces::Workspaces,
            &crate::stream_workspaces::Streams,
            Option<&Overview>,
        ),
        (selected, glass): (Option<(WindowId, Pose)>, bool),
    ) {
        let now = self.now;
        let spread = overview.and_then(|open| open.pose(window.id, now, window.pose(now)));
        let stream = streams.of_surface(window.wl_surface());
        if let (Some(pose), Some(overview)) = (spread, overview) {
            let lifted = selected.filter(|&(id, _)| id == window.id && stream.is_none());
            if pose.frame.overlaps(output_area(output).to_f64()) {
                if let Some(stream) = stream {
                    let shown = workspaces.is_active(window.workspace);
                    self.spread_stream(stream, window, pose, overview, (shown, glass));
                }
                self.spread_window(window, pose, dimmed, overview, lifted, glass);
                self.rounded = None;
            }
            return;
        }
        let Some(offset) = workspaces
            .window_offset(window, output, now)
            .filter(|_| window.drawn())
        else {
            return;
        };
        let opacity = workspaces.window_opacity(window, now);
        if let Some(stream) = stream {
            let mut pose = window.pose(now);
            pose.frame.loc.x += offset;
            let accent = self.accent();
            self.stream_lost(stream, (pose.frame, 0.0, 1.0), accent, (glass, opacity));
        }
        self.window_on_workspace(window, dimmed, output, offset, opacity);
    }

    fn paint_windows(
        &mut self,
        output: &Output,
        scene: SceneWindows<'_>,
        dimmed: Vec<f32>,
        under_glass: &mut Vec<OutputElement>,
    ) {
        let now = self.now;
        let SceneWindows {
            windows,
            leaving,
            closing: gone,
            workspaces,
            streams,
            snapping,
            overview,
            scratchpad_pane,
            glass,
        } = scene;
        let windows_ids: Vec<WindowId> = windows.iter().map(|window| window.id).collect();
        let selected = selected_in_overview(overview, windows, now);
        if let Some(overview) = overview
            && let Some(id) = overview.title_window()
            && let Some(window) = windows.iter().find(|window| window.id == id)
            && streams.of_surface(window.wl_surface()).is_none()
            && let Some(pose) = overview.pose(id, now, window.pose(now))
            && pose.frame.overlaps(output_area(output).to_f64())
        {
            self.overview_title(output, overview, pose, glass);
        }
        // Topmost first, so each goes right after the window it stays under.
        self.closings_under(gone, &windows_ids, None);
        // The scratchpad's windows go over the rest, glass between.
        let mut scratchpad = workspaces
            .scratchpad_shown(&output.name(), now)
            .map(|alpha| (scratchpad_pane, alpha));
        for (window, dimmed) in order_windows(windows, dimmed, overview, selected, now) {
            if window.workspace != SCRATCHPAD
                && let Some(pane) = scratchpad.take()
            {
                self.covered_frames.clear();
                self.glass_across(output, pane, glass);
                self.elements.append(under_glass);
            }
            self.leaving_over(leaving, Some(window.id));
            self.paint_window_entry(
                output,
                (window, dimmed),
                (workspaces, streams, overview),
                (selected, glass),
            );
            if let Some(snapping) = snapping.filter(|snapping| snapping.window == window.id) {
                self.snap_preview(snapping, glass);
            }
            self.closings_under(gone, &windows_ids, Some(window.id));
        }
        if let Some(pane) = scratchpad {
            self.glass_across(output, pane, glass);
            self.elements.append(under_glass);
        }
    }

    fn paint_overview_backdrop(
        &mut self,
        output: &Output,
        shell: &Shell,
        bounds: Rectangle<i32, Logical>,
    ) {
        let Some(overview) = shell.overview.as_ref() else {
            return;
        };
        if let Some((workspace, card, shown)) = overview.asking(output, self.now)
            && let Some(stream) = shell.streams.of_workspace(workspace)
            && let Some(question) = &stream.question
        {
            let alpha = shown * overview.progress(self.now) as f32;
            self.stream_question(
                stream,
                (question, question.places(card)),
                shell.desktop.glass,
                alpha,
            );
        }
        let ringed = [
            shell.workspaces.row(&output.name()).map(Row::active),
            overview.drop_target(shell.pointer, self.now),
        ];
        self.overview_backdrop(output, overview, shell, bounds, &ringed);
    }
}

struct SceneWindows<'a> {
    windows: &'a mut [Window],
    leaving: &'a [Leaving],
    closing: &'a [Closing],
    workspaces: &'a crate::workspaces::Workspaces,
    streams: &'a crate::stream_workspaces::Streams,
    snapping: Option<&'a Snapping>,
    overview: Option<&'a Overview>,
    scratchpad_pane: &'a Id,
    glass: bool,
}

fn selected_in_overview(
    overview: Option<&Overview>,
    windows: &[Window],
    now: Instant,
) -> Option<(WindowId, Pose)> {
    let overview = overview?;
    let id = overview.selected()?;
    let window = windows.iter().find(|window| window.id == id)?;
    let pose = overview.pose(id, now, window.pose(now))?;
    Some((id, pose))
}

fn order_windows<'a>(
    windows: &'a mut [Window],
    dimmed: Vec<f32>,
    overview: Option<&Overview>,
    selected: Option<(WindowId, Pose)>,
    now: Instant,
) -> Vec<(&'a mut Window, f32)> {
    // Minimizing, windows go over the ones left shown, which the focus
    // passing to them raised; a window dragged in the overview, or going
    // into a workspace's picture, goes over them all, and the one selected
    // there over the rest, with its highlight.
    let above = |id| overview.is_some_and(|overview| overview.above(id, now));
    let lifted = |id| selected.is_some_and(|(selected, _)| selected == id);
    let mut order: Vec<_> = windows.iter_mut().zip(dimmed).rev().collect();
    order.sort_by_key(|(window, _)| {
        (
            !above(window.id),
            !lifted(window.id),
            window.workspace != SCRATCHPAD,
            !window.minimized,
        )
    });
    order
}

/// The pointer's image as `output_elements` paints it over `output` at
/// `now`, and nothing else.
pub fn cursor_elements(
    renderer: &mut Renderer,
    assets: &Assets,
    output: &Output,
    target: &Target,
    shell: &Shell,
    now: Instant,
) -> Painted {
    let mut painter = Painter::new(
        renderer,
        assets,
        (&shell.desktop.look, &shell.typesetter),
        target,
        Place::of(output),
        now,
    );
    let (image, at) = cursor_for_output(shell, output);
    painter.cursor_with(&shell.cursor, &image, at);
    let elements = painter.finished();
    Painted {
        cursor: 0..elements.len(),
        wallpaper: elements.len(),
        elements,
    }
}

/// The pointer's image by itself, its top left corner at the origin.
pub struct CursorImage {
    pub elements: Vec<OutputElement>,
    /// Where the image is around the pointer, which is at the origin.
    pub area: Rectangle<i32, Physical>,
}

/// The pointer's image at `scale`. None while it is hidden.
pub fn cursor_image(
    renderer: &mut Renderer,
    assets: &Assets,
    shell: &Shell,
    scale: f64,
    now: Instant,
) -> Option<CursorImage> {
    let place = Place {
        origin: Point::default(),
        scale: Scale::from(scale),
        area: None,
    };
    let mut painter = Painter::new(
        renderer,
        assets,
        (&shell.desktop.look, &shell.typesetter),
        &Target::SDR,
        place,
        now,
    );
    painter.cursor(&shell.cursor, Point::default());
    let area = painter
        .elements
        .iter()
        .map(|element| element.geometry)
        .reduce(Rectangle::merge)?;
    let elements = painter
        .elements
        .into_iter()
        .map(|element| element.moved(Point::default() - area.loc))
        .collect();
    Some(CursorImage { elements, area })
}

/// The cursor image and logical position drawn on `output`.
fn cursor_for_output(shell: &Shell, output: &Output) -> (cursor::CursorImage, Point<f64, Logical>) {
    if shell.stream_display.as_ref() != Some(output)
        && let Some(pc) = &shell.pc_pointer
    {
        return (pc.image.clone(), pc.location);
    }
    (shell.cursor.shown(), shell.pointer)
}

struct Painter<'a> {
    renderer: &'a mut Renderer,
    assets: &'a Assets,
    look: &'a Look,
    typesetter: &'a Typesetter,
    place: Place,
    target: &'a Target,
    now: Instant,
    elements: Vec<OutputElement>,
    blackout: Option<&'a [WindowId]>,
    rounded: Option<f64>,
    corner_scale: f32,
    live_corner_scale: Option<f32>,
    covered_frames: Vec<(Rectangle<f64, Logical>, f64)>,
    promoted_popups: Vec<WlSurface>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LayerParts {
    All,
    PopupsOnly,
    SurfacesOnly,
}

#[derive(Debug, Clone, Copy)]
struct Posing {
    origin: Point<f64, Physical>,
    stretch: Scale<f64>,
    moved: Point<f64, Physical>,
}

impl Default for Posing {
    fn default() -> Self {
        Self {
            origin: Point::default(),
            stretch: Scale::from(1.0),
            moved: Point::default(),
        }
    }
}

impl Posing {
    fn in_place(&self) -> bool {
        self.moved == Point::default() && self.stretch == Scale::from(1.0)
    }
}

const BLACK: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
const SCRATCHPAD_DIM: [f32; 4] = [0.0, 0.0, 0.0, 0.4];

struct Covered {
    workspace: WorkspaceId,
    frame: Rectangle<i32, Logical>,
    id: Id,
}

struct Framing {
    pose: Pose,
    decor: f64,
    titlebar: f64,
    content: Rectangle<f64, Logical>,
    real_content: Rectangle<i32, Logical>,
    surface_offset: Point<i32, Logical>,
    corners: i32,
    live_corners: f64,
}

impl Framing {
    fn new(window: &Window, pose: Pose, live_corner_scale: Option<f32>) -> Self {
        let real = window.frame();
        let scale = |shown: f64, real: i32| {
            if real > 0 {
                shown / f64::from(real)
            } else {
                1.0
            }
        };
        let decor = scale(pose.frame.size.w, real.size.w);
        // As tall a share of the frame as at rest, as in a picture of it.
        let titlebar = f64::from(window.titlebar_height()) * scale(pose.frame.size.h, real.size.h);
        let geometry = window.geometry();
        let corners = window.corner_radius();
        let live_corners = live_corner_scale.map_or_else(
            || f64::from(corners),
            |scale| f64::from(window.base_corner_radius()) * f64::from(scale),
        );
        Self {
            pose,
            decor,
            titlebar,
            content: Rectangle::new(
                pose.frame.loc + Point::from((0.0, titlebar)),
                (pose.frame.size.w, pose.frame.size.h - titlebar).into(),
            ),
            real_content: Rectangle::new(window.content_origin(), geometry.size),
            surface_offset: Point::default() - geometry.loc,
            corners,
            live_corners,
        }
    }

    fn radius(&self) -> f64 {
        self.live_corners * self.decor * self.pose.round
    }
}

impl<'a> Painter<'a> {
    fn new(
        renderer: &'a mut Renderer,
        assets: &'a Assets,
        (look, typesetter): (&'a Look, &'a Typesetter),
        target: &'a Target,
        place: Place,
        now: Instant,
    ) -> Self {
        Self {
            renderer,
            assets,
            look,
            typesetter,
            place,
            target,
            now,
            elements: Vec::new(),
            blackout: None,
            rounded: None,
            corner_scale: look.corner_scale,
            live_corner_scale: None,
            covered_frames: Vec::new(),
            promoted_popups: Vec::new(),
        }
    }

    fn rounded(&self, radius: f64) -> f64 {
        radius * f64::from(self.corner_scale)
    }

    fn shape(&mut self, mut rect: RoundedRect) {
        rect.recolor(|color| self.target.color(color));
        self.elements.push(rect.element(self.place.scale));
    }

    fn picture(&mut self, mut element: OutputElement) {
        if let Draw::Texture(sampled) = element.draw {
            element.draw = shaped(sampled, element.geometry, None, self.target.sdr);
        }
        self.elements.push(element);
    }

    fn texture(&mut self, id: Id, frame: Rectangle<f64, Logical>, texture: &Texture, alpha: f32) {
        let mut element = Element::new(
            id,
            edges(self.place.physical_rect(frame)),
            Draw::Texture(whole(texture)),
        );
        element.alpha = alpha;
        self.picture(element);
    }

    fn rounded_texture(
        &mut self,
        id: Id,
        frame: Rectangle<f64, Logical>,
        texture: &Texture,
        (radius, opaque): (f64, bool),
        alpha: f32,
    ) {
        let shape = self.place.physical_rect(frame);
        let dst = edges(shape);
        let radii = Radii::all(radius).scaled(self.place.scale.x);
        let mut element = Element::new(
            id,
            dst,
            shaped(whole(texture), dst, Some((shape, radii)), self.target.sdr),
        );
        element.alpha = alpha;
        if opaque && alpha >= 1.0 {
            element.opaque = within_corners(shape, radii.top_left, self.look.simple_corners);
        }
        self.elements.push(element);
    }

    fn pixels(
        &mut self,
        pixels: &Pixels,
        at: Point<f64, Logical>,
        size: Option<Size<f64, Logical>>,
        alpha: f32,
    ) {
        let texture = match pixels.texture(self.renderer) {
            Ok(texture) => texture,
            Err(error) => {
                if !error.is_device_lost() {
                    tracing::warn!("a picture cannot be drawn: {error}");
                }
                return;
            }
        };
        let size = size.unwrap_or_else(|| pixels.logical_size().to_f64());
        let mut element = Element::new(
            pixels.id(),
            edges(self.place.physical_rect(Rectangle::new(at, size))),
            Draw::Texture(whole(&texture)),
        );
        element.alpha = alpha;
        self.picture(element);
    }

    fn text(
        &mut self,
        text: &Text,
        at: Point<f64, Logical>,
        stretch: (f64, f64),
        color: [f32; 4],
        alpha: f32,
    ) {
        let bounds = self.place.area.unwrap_or_else(|| {
            Rectangle::new(
                (-EVERYWHERE, -EVERYWHERE).into(),
                (2 * EVERYWHERE, 2 * EVERYWHERE).into(),
            )
        });
        let across = self.place.scale.x * stretch.0;
        let down = self.place.scale.y * stretch.1;
        let mut placed = Vec::new();
        for run in &text.runs {
            let glyphs = text::Run {
                foreground: straight(color),
                face: &run.face,
                ppem: run.size * down,
                stretch: across / down,
                skew: run.skew,
                embolden: run.embolden,
            };
            let pens = run.glyphs.iter().map(|glyph| {
                let pen = Point::from((
                    f64::from(glyph.x) * stretch.0,
                    f64::from(glyph.y) * stretch.1,
                ));
                (glyph.id, self.place.physical(at + pen))
            });
            match self
                .assets
                .glyphs
                .place(self.renderer, glyphs, pens, bounds)
            {
                Ok((more, _)) => placed.extend(more),
                Err(error) if !error.is_device_lost() => {
                    tracing::warn!("cannot place a title's glyphs: {error}");
                }
                Err(_) => {}
            }
        }
        let color = self.target.color(color);
        let mut pieces = text.pieces.borrow_mut();
        let first = self.elements.len();
        text::drawn(&placed, color, &mut pieces, &mut self.elements);
        for element in &mut self.elements[first..] {
            element.alpha *= alpha;
        }
    }

    fn finished(self) -> Vec<OutputElement> {
        let assets = self.assets;
        if let Err(error) = assets
            .glyphs
            .flush(self.renderer, &mut assets.raster.borrow_mut())
            && !error.is_device_lost()
        {
            tracing::warn!("cannot rasterize the glyphs of titles: {error}");
        }
        self.elements
    }

    fn icon(
        &mut self,
        id: Id,
        texture: Texture,
        area: Rectangle<f64, Logical>,
        color: [f32; 4],
        alpha: f32,
    ) {
        let color = self.target.color(color);
        self.elements.push(titlebar::icon(
            id,
            texture,
            (area, self.place.scale),
            color,
            alpha,
        ));
    }

    fn solid(&mut self, id: Id, area: Rectangle<i32, Physical>, color: [f32; 4]) {
        self.elements.push(Element::new(
            id,
            area,
            Draw::Solid(self.target.color(color)),
        ));
    }

    fn surface_tree(&mut self, surface: &WlSurface, origin: Point<f64, Physical>, alpha: f32) {
        self.posed_surface_tree(surface, origin, alpha, Posing::default());
    }

    fn posed_surface_tree(
        &mut self,
        surface: &WlSurface,
        origin: Point<f64, Physical>,
        alpha: f32,
        posing: Posing,
    ) {
        let elements = self.tree(surface, origin, alpha, posing);
        let conversions = conversions(surface, self.target);
        self.elements
            .extend(elements.into_iter().map(|mut element| {
                let conversion = conversions
                    .iter()
                    .find(|(id, _)| *id == element.id)
                    .map(|&(_, conversion)| conversion);
                match (element.draw, conversion) {
                    (Draw::Texture(sampled), Some(conversion)) => {
                        element.draw = shaped(sampled, element.geometry, None, Some(conversion));
                    }
                    (Draw::Solid(color), Some(conversion)) => {
                        element.draw = Draw::Solid(conversion.apply(color));
                    }
                    (draw, _) => element.draw = draw,
                }
                element
            }));
    }

    fn tree(
        &mut self,
        surface: &WlSurface,
        origin: Point<f64, Physical>,
        alpha: f32,
        posing: Posing,
    ) -> Vec<OutputElement> {
        self.shaped_tree(surface, origin, alpha, posing, None)
    }

    fn shaped_tree(
        &mut self,
        surface: &WlSurface,
        origin: Point<f64, Physical>,
        alpha: f32,
        posing: Posing,
        shape: Option<(Rectangle<f64, Physical>, Radii)>,
    ) -> Vec<OutputElement> {
        let Posing {
            origin: from,
            stretch,
            moved,
        } = posing;
        let at = Point::from((
            moved.x + from.x + (origin.x - from.x) * stretch.x,
            moved.y + from.y + (origin.y - from.y) * stretch.y,
        ));
        let scale = Scale::from((
            self.place.scale.x * stretch.x,
            self.place.scale.y * stretch.y,
        ));
        let painting = canvas::Painting {
            now: self.now,
            target: self.target,
            area: self.place.area,
            glyphs: &self.assets.glyphs,
            icons: &self.assets.theme_icons,
            raster: &self.assets.raster,
            shape,
            stretch,
            display: true,
        };
        scene::surface_elements(self.renderer, surface, at, scale, alpha, painting)
    }

    fn window_on_workspace(
        &mut self,
        window: &mut Window,
        dimmed: f32,
        output: &Output,
        offset: f64,
        opacity: f32,
    ) {
        let mut pose = window.pose(self.now);
        pose.frame.loc.x += offset;
        pose.alpha *= opacity;
        let start = self.elements.len();
        let covers_before = self.covered_frames.len();
        self.window(window, pose, dimmed);
        if offset == 0.0 {
            return;
        }
        let area = output_area(output).to_f64();
        let slid = Rectangle::new(area.loc + Point::from((offset, 0.0)), area.size);
        let mut idx = covers_before;
        while idx < self.covered_frames.len() {
            if let Some(clipped) = self.covered_frames[idx].0.intersection(slid) {
                self.covered_frames[idx].0 = clipped;
                idx += 1;
            } else {
                self.covered_frames.swap_remove(idx);
            }
        }
        let bounds = edges(self.place.physical_rect(slid));
        let drawn = self.elements.split_off(start);
        self.elements
            .extend(drawn.into_iter().map(|element| element.clipped(bounds)));
    }

    fn record_window_cover(
        &mut self,
        window: &Window,
        framing: &Framing,
        surfaces_start: usize,
        reshaping: bool,
    ) {
        if framing.pose.alpha < 1.0
            || reshaping
            || self.rounded.is_some()
            || window.asked_content().is_some()
        {
            return;
        }
        let content = self.place.physical_rect(framing.content);
        let radius = framing.radius() * self.place.scale.x;
        if window_covers_interior(
            content,
            radius,
            self.look.simple_corners,
            &self.elements[surfaces_start..],
        ) {
            self.covered_frames
                .push((framing.pose.frame, framing.radius()));
        }
    }

    fn window(&mut self, window: &mut Window, pose: Pose, dimmed: f32) {
        let pose = Pose {
            alpha: pose.alpha * window.opacity,
            ..pose
        };
        if self.blackout.is_some_and(|out| out.contains(&window.id)) {
            self.blacked_out(window, pose);
            return;
        }
        let bent = window.motion.and_then(|motion| motion.bent(self.now));
        if let (Some(lamp), Some(along)) = (&window.lamp, bent) {
            let bands = lamp.elements(self.place, along, self.now, self.target.sdr);
            self.elements.extend(bands);
            return;
        }
        let reshaping = window.motion.and_then(|motion| motion.reshaping(self.now));
        if let (Some(before), Some(share)) = (&window.reshaped, reshaping) {
            self.picture(before.element(self.place, pose, share as f32));
        }
        let framing = Framing::new(window, pose, self.live_corner_scale);
        let covered = frame_covered_by(pose.frame, framing.radius(), &self.covered_frames);
        if dimmed > 0.0 {
            self.dim(window, &framing, dimmed);
        }
        let surfaces_start = self.elements.len();
        self.surfaces(window, &framing);
        self.record_window_cover(window, &framing, surfaces_start, reshaping.is_some());
        // One drawn as a card casts none, as cards do.
        if window.gets_shadow() && pose.round > 0.0 && self.rounded.is_none() {
            // Keep the canvas floor behind this window's own border and shadow
            // so behind-window glass and gauges read the scene underneath, while
            // leaving `content_floor` right below the canvas' own elements so
            // intra-window glass excludes border, shadow, and desktop wallpaper.
            let floor = crate::canvas::floor_ids(window.wl_surface()).and_then(
                |(floor_id, content_floor_id)| {
                    let index = self
                        .elements
                        .iter()
                        .rposition(|element| element.id == floor_id)?;
                    let floor = self.elements[index].clone();
                    self.elements[index].id = content_floor_id;
                    Some(floor)
                },
            );
            if !covered {
                self.border(window, &framing);
                self.shadow(window, &framing);
            }
            if let Some(floor) = floor {
                self.elements.push(floor);
            }
        }
    }

    fn rotate_button(&mut self, output: &Output, shell: &Shell) {
        let Some(area) = shell.rotate_button.shown(output, self.now) else {
            return;
        };
        let button = &shell.rotate_button;
        let pixels = (rotation::ICON * self.place.scale.x).ceil() as u32;
        if let Some(icon) = self.assets.theme_icons.icon(
            &[rotation::ICON_NAME],
            icon::Drawing::square(pixels, self.place.scale.x),
        ) {
            let inset = (rotation::SIZE - rotation::ICON) / 2.0;
            let at = area.loc - self.place.origin.to_f64() + Point::from((inset, inset));
            let ink = CardGlass::for_look(self.look).ink;
            self.icon(
                button.icon,
                icon.texture,
                Rectangle::new(at, (rotation::ICON, rotation::ICON).into()),
                ink,
                1.0,
            );
        }
        self.card(
            &button.ids,
            area,
            rotation::SIZE / 2.0,
            1.0,
            shell.desktop.glass,
        );
    }

    fn border(&mut self, window: &Window, framing: &Framing) {
        let Some(border) = self.look.border else {
            return;
        };
        let width = f64::from(border.width) * framing.decor;
        let frame = framing.pose.frame;
        let area = Rectangle::new(
            frame.loc - self.place.origin.to_f64() - Point::from((width, width)),
            frame.size + Size::from((2.0 * width, 2.0 * width)),
        );
        let radii = Radii::all(framing.radius() + width);
        // Its inside runs a pixel under the window's edge: met edge to edge,
        // what lies behind would show between their smoothed curves.
        let tucked = 1.0 / self.place.scale.x;
        let alpha = framing.pose.alpha * framing.pose.round as f32;
        let looks = match border.colors {
            None => [
                (WindowBorder::neutral(self.look.dark), 1.0),
                (WindowBorder::neutral(self.look.dark), 0.0),
            ],
            Some([focused, others]) => {
                let in_use = window.in_use.value(self.now) as f32;
                [(focused, in_use), (others, 1.0 - in_use)]
            }
        };
        for ((gradient, share), id) in looks.into_iter().zip(window.ids.border) {
            if share <= 0.0 {
                continue;
            }
            self.shape(
                RoundedRect::new(id, area, gradient.start, radii, alpha * share)
                    .shaded_along(gradient.end, gradient.angle)
                    .hollowed([width + tucked; 4]),
            );
        }
    }

    fn glass_across(&mut self, output: &Output, (pane, alpha): (&Id, f32), glass: bool) {
        let area = Rectangle::from_size(output_area(output).size.to_f64());
        let tint = if glass {
            CardGlass::for_look(self.look).backdrop
        } else {
            SCRATCHPAD_DIM
        };
        self.shape(RoundedRect::new(*pane, area, tint, Radii::default(), alpha));
    }

    fn blacked_out(&mut self, window: &Window, pose: Pose) {
        let framing = Framing::new(window, pose, self.live_corner_scale);
        let covered = frame_covered_by(pose.frame, framing.radius(), &self.covered_frames);
        self.shape(RoundedRect::new(
            window.ids.blackout,
            Rectangle::new(pose.frame.loc - self.place.origin.to_f64(), pose.frame.size),
            BLACK,
            Radii::all(framing.radius()),
            pose.alpha,
        ));
        if pose.alpha >= 1.0 && self.rounded.is_none() {
            self.covered_frames.push((pose.frame, framing.radius()));
        }
        if !covered && window.gets_shadow() && pose.round > 0.0 {
            self.border(window, &framing);
            self.shadow(window, &framing);
        }
    }

    fn shadow(&mut self, window: &Window, framing: &Framing) {
        let alpha = framing.pose.alpha * framing.pose.round as f32;
        let in_use = window.in_use.value(self.now) as f32;
        let looks = [(true, in_use), (false, 1.0 - in_use)];
        for (active, share) in looks.into_iter().filter(|&(_, share)| share > 0.0) {
            let pieces = self.assets.shadows.elements(
                self.renderer,
                &window.ids.shadow[usize::from(active)],
                Cast::Window {
                    active,
                    radius: framing.corners,
                },
                framing.pose.frame,
                framing.decor,
                (self.place.origin, self.place.scale),
                alpha * share,
            );
            for piece in pieces {
                self.picture(piece);
            }
        }
    }

    fn dim(&mut self, window: &Window, framing: &Framing, dimmed: f32) {
        let frame = framing.pose.frame;
        self.shape(RoundedRect::new(
            window.ids.dim,
            Rectangle::new(frame.loc - self.place.origin.to_f64(), frame.size),
            [0.0, 0.0, 0.0, DIM],
            Radii::all(framing.radius()),
            framing.pose.alpha * dimmed,
        ));
    }

    fn snap_preview(&mut self, snapping: &Snapping, glass: bool) {
        let preview = snapping.preview(self.now);
        let area = Rectangle::new(preview.loc - self.place.origin.to_f64(), preview.size);
        let radius = self.rounded(f64::from(CORNER_RADIUS));
        let radii = Radii::all(radius);
        let opacity = snapping.opacity(self.now) as f32;
        if glass {
            let shadow_radius = self.look.rounded(f64::from(CORNER_RADIUS)).round() as i32;
            self.card_shadow(&snapping.shadow_ids, preview, shadow_radius, opacity);
            let card = CardGlass::for_look(self.look);
            self.shape(RoundedRect::new(
                snapping.id,
                area,
                card.tint,
                radii,
                opacity,
            ));
            return;
        }
        let [r, g, b, _] = meridian_accent::rgba(self.look.accent);
        let alpha = SNAP_PREVIEW;
        self.shape(RoundedRect::new(
            snapping.id,
            area,
            [r * alpha, g * alpha, b * alpha, alpha],
            radii,
            opacity,
        ));
    }

    fn switcher_thumbnails(&mut self, switcher: &Switcher, alpha: f32) {
        let origin = self.place.origin.to_f64();
        for thumbnail in &switcher.thumbnails {
            let Some(texture) = &thumbnail.texture else {
                continue;
            };
            if self
                .blackout
                .is_some_and(|out| out.contains(&thumbnail.window))
            {
                self.shape(RoundedRect::new(
                    thumbnail.element,
                    Rectangle::new(thumbnail.frame.loc - origin, thumbnail.frame.size),
                    BLACK,
                    Radii::default(),
                    alpha,
                ));
                continue;
            }
            self.texture(thumbnail.element, thumbnail.frame, texture, alpha);
        }
    }

    fn switcher(&mut self, output: &Output, switcher: Option<&Switcher>, glass: bool) {
        let Some(switcher) = switcher.filter(|switcher| &switcher.output == output) else {
            return;
        };
        let alpha = switcher.alpha(self.now);
        if alpha <= 0.0 {
            return;
        }
        let origin = self.place.origin.to_f64();
        if let Some(title) = &switcher.title {
            let text = title.size.to_f64()
                - Size::from((2.0 * overview::TITLE_PAD_X, 2.0 * overview::TITLE_PAD_Y));
            let at = switcher::title_at(switcher.panel, text);
            self.text(&title.text, at, (1.0, 1.0), title.ink, alpha);
        }
        self.switcher_thumbnails(switcher, alpha);
        if switcher.selected_slot().is_some() {
            let slot = switcher.highlight.value(self.now);
            let reach = Point::from((switcher::HIGHLIGHT, switcher::HIGHLIGHT));
            let area = Rectangle::new(
                slot.loc - origin - reach,
                slot.size + reach.to_size().upscale(2.0),
            );
            let radii = Radii::all(self.rounded(switcher::HIGHLIGHT_RADIUS));
            let card = CardGlass::for_look(self.look);
            let tint = card.selected;
            if glass {
                self.shape(
                    RoundedRect::new(
                        switcher.highlight_rim_id,
                        area,
                        card.inset_rim,
                        radii,
                        alpha,
                    )
                    .hollowed([1.0; 4]),
                );
            }
            self.shape(RoundedRect::new(
                switcher.highlight_id,
                area,
                tint,
                radii,
                alpha,
            ));
        }
        self.card(
            &switcher.card,
            switcher.panel,
            switcher::PANEL_RADIUS,
            alpha,
            glass,
        );
    }

    fn card(
        &mut self,
        ids: &CardIds,
        frame: Rectangle<f64, Logical>,
        radius: f64,
        alpha: f32,
        glass: bool,
    ) {
        let shadow_radius = self.look.rounded(radius) as i32;
        let radius = self.rounded(radius);
        self.card_shadow(&ids.shadow, frame, shadow_radius, alpha);
        let area = Rectangle::new(frame.loc - self.place.origin.to_f64(), frame.size);
        let radii = Radii::all(radius);
        if glass {
            let card = CardGlass::for_look(self.look);
            self.shape(RoundedRect::new(ids.fill, area, card.tint, radii, alpha));
        } else {
            self.plain_card((&ids.fill, &ids.rim), area, radii, alpha);
        }
    }

    fn card_shadow(
        &mut self,
        ids: &SliceIds,
        frame: Rectangle<f64, Logical>,
        radius: i32,
        alpha: f32,
    ) {
        let pieces = self.assets.shadows.elements(
            self.renderer,
            ids,
            Cast::Card { radius },
            frame,
            1.0,
            (self.place.origin, self.place.scale),
            alpha,
        );
        for piece in pieces {
            self.picture(piece);
        }
    }

    fn plain_card(
        &mut self,
        (fill_id, rim): (&Id, &Id),
        area: Rectangle<f64, Logical>,
        radii: Radii,
        alpha: f32,
    ) {
        let look = CardGlass::for_look(self.look);
        self.shape(RoundedRect::new(*rim, area, look.plain_rim, radii, alpha).hollowed([1.0; 4]));
        self.shape(RoundedRect::new(*fill_id, area, look.plain, radii, alpha));
    }

    fn snap_layouts(&mut self, output: &Output, layouts: Option<&SnapLayouts>, glass: bool) {
        let Some(layouts) = layouts.filter(|layouts| &layouts.output == output) else {
            return;
        };
        let alpha = layouts.alpha(self.now);
        if alpha <= 0.0 {
            return;
        }
        let origin = self.place.origin.to_f64();
        let [r, g, b, _] = meridian_accent::rgba(self.look.accent);
        for (index, part) in layouts.parts.iter().enumerate() {
            let color = if layouts.hovered == Some(index) {
                [r, g, b, 1.0]
            } else {
                snap_layouts::PART_COLOR
            };
            self.shape(RoundedRect::new(
                part.id,
                Rectangle::new(part.area.loc - origin, part.area.size),
                color,
                Radii::all(self.rounded(snap_layouts::PART_RADIUS)),
                alpha,
            ));
        }
        self.card(
            &layouts.card,
            layouts.panel,
            snap_layouts::PANEL_RADIUS,
            alpha,
            glass,
        );
    }

    fn curtain(&mut self, output: &Output, curtain: Option<&Curtain>) {
        let Some(curtain) = curtain else {
            return;
        };
        let alpha = curtain.alpha(self.now);
        let size = self.place.output_size(output);
        self.solid(
            curtain.id,
            Rectangle::from_size(size),
            [0.0, 0.0, 0.0, alpha],
        );
    }

    fn idle_dim(&mut self, output: &Output, dim: Option<&IdleDim>) {
        let Some(dim) = dim else {
            return;
        };
        let size = self.place.output_size(output);
        self.solid(
            dim.id,
            Rectangle::from_size(size),
            [0.0, 0.0, 0.0, dim.alpha(self.now)],
        );
    }

    fn theme_fade(&mut self, output: &Output, fade: Option<&ThemeFade>) {
        let Some((fade, alpha)) = fade.and_then(|fade| Some((fade, fade.alpha(self.now)?))) else {
            return;
        };
        let Some(picture) = fade
            .pictures
            .iter()
            .find(|picture| &picture.output == output)
        else {
            return;
        };
        let Some(transform) = theme_fade::turned(picture.transform, output.current_transform())
        else {
            return;
        };
        // Drawn in the display's colors already.
        let mut sampled = whole(&picture.texture);
        sampled.transform = transform;
        let mut element = Element::new(
            picture.id,
            Rectangle::from_size(self.place.output_size(output)),
            Draw::Texture(sampled),
        );
        element.alpha = alpha;
        self.elements.push(element);
    }

    fn performance(&mut self, output: &Output, panel: Option<&performance::Panel>, glass: bool) {
        let Some(panel) = panel else {
            return;
        };
        let size = panel.card_size();
        let zone = map_of(output).usable().to_f64();
        let at = Point::from((
            (zone.loc.x + zone.size.w - size.w - performance::MARGIN).round(),
            zone.loc.y + performance::MARGIN,
        ));
        let origin = self.place.origin.to_f64();
        let text = origin + at + Point::from((performance::PADDING, performance::PADDING));
        self.text(&panel.text, text, (1.0, 1.0), panel.ink, 1.0);
        let ids = &panel.ids;
        let shadow_radius = self.look.rounded(performance::RADIUS) as i32;
        let radius = self.rounded(performance::RADIUS);
        self.card_shadow(
            &ids.shadow,
            Rectangle::new(origin + at, size),
            shadow_radius,
            1.0,
        );
        let card = Rectangle::new(at, size);
        let radii = Radii::all(radius);
        if glass {
            let look = CardGlass::for_look(self.look);
            self.shape(RoundedRect::new(ids.tint, card, look.tint, radii, 1.0));
        } else {
            self.plain_card((&ids.tint, &ids.rim), card, radii, 1.0);
        }
    }

    fn overview_title(&mut self, output: &Output, overview: &Overview, pose: Pose, glass: bool) {
        let Some(title) = &overview.title else {
            return;
        };
        let size = title.size.to_f64();
        let pill = overview::title_pill_rect(pose.frame, size, crate::layers::usable_area(output));
        let at = pill.loc;
        let alpha = overview.progress(self.now) as f32;
        let text = at
            + Point::from((
                overview::TITLE_PAD_X,
                ((size.h - title.text.size.h) / 2.0).max(0.0),
            ));
        let rect = Rectangle::new(at - self.place.origin.to_f64(), size);
        let radii = Radii::all(size.h / 2.0);
        if glass {
            let card = CardGlass::for_look(self.look);
            self.text(&title.text, text, (1.0, 1.0), card.ink, alpha);
            self.card_shadow(
                &overview.title_shadow,
                pill,
                (size.h / 2.0).round() as i32,
                alpha,
            );
            self.shape(RoundedRect::new(
                overview.title_pill,
                rect,
                card.tint,
                radii,
                alpha,
            ));
        } else {
            self.text(&title.text, text, (1.0, 1.0), title.ink, alpha);
            self.shape(RoundedRect::new(
                overview.title_pill,
                rect,
                overview::TITLE_PILL,
                radii,
                alpha,
            ));
        }
    }

    fn spread_window(
        &mut self,
        window: &mut Window,
        pose: Pose,
        dimmed: f32,
        overview: &Overview,
        selected: Option<(WindowId, Pose)>,
        glass: bool,
    ) {
        if overview.closer() == Some(window.id) && self.rounded.is_none() {
            self.overview_close_button(overview, pose, glass);
        }
        let rim = overview.close_rim(window.id, self.now);
        if rim > 0.0 && self.rounded.is_none() {
            self.overview_close_rim(overview, pose, window.frame().size.w, rim);
        }
        if self.rounded.is_none() {
            self.overview_highlight(overview, window, selected, glass);
        }
        self.window(window, pose, dimmed);
    }

    fn overview_close_button(&mut self, overview: &Overview, pose: Pose, glass: bool) {
        let alpha = overview.progress(self.now) as f32;
        let hovered = glass && overview.close_hovered();
        let pressed = glass && overview.close_pressed();
        let area = overview::close_button_area(pose.frame, hovered, pressed);
        let origin = self.place.origin.to_f64();
        let (tint, ink) = if glass {
            let card = CardGlass::for_look(self.look);
            if pressed {
                (card.destructive_pressed, overview::WHITE_INK)
            } else if hovered {
                (card.destructive, overview::WHITE_INK)
            } else {
                (card.tint, card.ink)
            }
        } else {
            (overview::CLOSE_COLOR, overview::WHITE_INK)
        };
        let pixels = (ICON_SIZE * self.place.scale.x).ceil() as u32;
        let icon = self.assets.theme_icons.icon(
            &["window-close-symbolic"],
            icon::Drawing::square(pixels, self.place.scale.x),
        );
        if let Some(icon) = icon {
            let inset = (area.size.w - ICON_SIZE) / 2.0;
            self.icon(
                overview.close_icon,
                icon.texture,
                Rectangle::new(
                    area.loc - origin + Point::from((inset, inset)),
                    (ICON_SIZE, ICON_SIZE).into(),
                ),
                ink,
                alpha,
            );
        }
        let radius = area.size.h / 2.0;
        if glass {
            self.card_shadow(&overview.close_shadow, area, radius as i32, alpha);
        }
        self.shape(RoundedRect::new(
            overview.close_button,
            Rectangle::new(area.loc - origin, area.size),
            tint,
            Radii::all(radius),
            alpha,
        ));
    }

    fn overview_close_rim(&mut self, overview: &Overview, pose: Pose, width: i32, alpha: f32) {
        let scale = if width > 0 {
            pose.frame.size.w / f64::from(width)
        } else {
            1.0
        };
        let reach = Point::from((overview::CLOSE_RIM, overview::CLOSE_RIM));
        let area = Rectangle::new(
            pose.frame.loc - self.place.origin.to_f64() - reach,
            pose.frame.size + reach.to_size().upscale(2.0),
        );
        let radius =
            self.rounded(f64::from(CORNER_RADIUS)) * scale * pose.round + overview::CLOSE_RIM;
        self.shape(
            RoundedRect::new(
                overview.close_rim,
                area,
                overview::CLOSE_RIM_COLOR,
                Radii::all(radius),
                alpha * pose.alpha,
            )
            .hollowed([overview::CLOSE_RIM; 4]),
        );
    }

    fn overview_highlight(
        &mut self,
        overview: &Overview,
        window: &Window,
        selected: Option<(WindowId, Pose)>,
        glass: bool,
    ) {
        let Some((_, pose)) = selected else {
            return;
        };
        let shown = overview.progress(self.now) as f32;
        let inner_radius = Framing::new(window, pose, self.live_corner_scale).radius();
        let dark = self.look.shell_is_dark();
        for shape in overview_highlight_shapes(
            (overview.highlight, overview.highlight_rim),
            pose.frame,
            self.place.origin.to_f64(),
            inner_radius,
            (dark, shown, glass),
        ) {
            self.shape(shape);
        }
    }

    fn overview_backdrop(
        &mut self,
        output: &Output,
        overview: &Overview,
        shell: &Shell,
        bounds: Rectangle<i32, Logical>,
        ringed: &[Option<WorkspaceId>],
    ) {
        let shown = overview.progress(self.now) as f32;
        self.overview_strip(output, overview, shell, ringed, shown);
        let glass = shell.desktop.glass;
        let cards = overview.cards(output, self.now);
        let backing = wallpaper::backing(
            self.renderer,
            &self.assets.wallpaper,
            glass,
            output,
            &shell.wallpaper.look,
            shell.wallpaper.picture.as_ref(),
            bounds,
            cards.iter().map(|card| card.index + 1).max().unwrap_or(0),
        )
        .unwrap_or_else(|error| {
            if !error.is_device_lost() {
                tracing::warn!("cannot draw the wallpaper: {error}");
            }
            None
        });
        for card in cards {
            self.card_layers(output, shell, &card, 1.0);
            if let Some(backing) = &backing {
                self.rounded_texture(
                    backing.cards[card.index],
                    card.frame,
                    &backing.texture,
                    (card.radius, true),
                    card.alpha,
                );
            }
        }
        let physical_area = Rectangle::from_size(self.place.output_size(output));
        let frosted = backing.and_then(|backing| backing.frosted);
        // The middle card grows out of the output, so what is under it
        // needs no fade of its own; with reduced motion the card only fades.
        let alpha = if shell.desktop.animations.reduced {
            shown
        } else {
            1.0
        };
        let color = overview::backdrop_color(self.look.shell_is_dark(), frosted.is_some());
        self.solid(overview.dim, physical_area, color.map(|c| c * alpha));
        if let Some((id, texture)) = frosted {
            let mut element = Element::new(id, physical_area, Draw::Texture(whole(&texture)));
            element.alpha = alpha;
            if alpha >= 1.0 {
                element.opaque = vec![physical_area];
            }
            self.picture(element);
        }
    }

    fn strip_marks(
        &mut self,
        thumbnail: &WorkspaceThumbnail,
        wanting: bool,
        covered: &[Covered],
        shown: f32,
    ) {
        let origin = self.place.origin.to_f64();
        let [r, g, b, _] = meridian_accent::rgba(self.look.accent);
        for covered in covered
            .iter()
            .filter(|covered| covered.workspace == thumbnail.workspace)
        {
            if let Some(picture) = thumbnail.picture_of(covered.frame) {
                self.shape(RoundedRect::new(
                    covered.id,
                    Rectangle::new(picture.loc - origin, picture.size),
                    BLACK,
                    Radii::default(),
                    shown,
                ));
            }
        }
        if wanting {
            let (across, inset) = (overview::ATTENTION_MARK, overview::ATTENTION_INSET);
            let frame = thumbnail.frame;
            let corner = Point::from((
                frame.loc.x + frame.size.w - inset - across,
                frame.loc.y + inset,
            ));
            self.shape(RoundedRect::new(
                thumbnail.mark,
                Rectangle::new(corner - origin, (across, across).into()),
                [r, g, b, 1.0],
                Radii::all(across / 2.0),
                shown,
            ));
        }
    }

    fn paint_strip_thumbnail(
        &mut self,
        thumbnail: &WorkspaceThumbnail,
        overview: &Overview,
        shell: &Shell,
        (wanting, covered, ringed): (&[WorkspaceId], &[Covered], &[Option<WorkspaceId>]),
        (origin, accent, shown): (Point<f64, Logical>, [f32; 4], f32),
    ) {
        let radius = overview.picture_radius(thumbnail);
        if let Some(stream) = shell.streams.of_workspace(thumbnail.workspace) {
            let active = shell.workspaces.is_active(thumbnail.workspace);
            let thrown = shell
                .windows
                .iter()
                .find(|window| window.workspace == thumbnail.workspace)
                .map_or(0.0, |window| overview.close_rim(window.id, self.now));
            let color = stream::ring_color([accent[0], accent[1], accent[2], 1.0], thrown);
            let closer = overview.stream_closer() == Some(thumbnail.workspace);
            self.stream_in_strip(
                stream,
                (thumbnail, radius),
                (active, closer, color),
                (shell.desktop.glass, shown),
            );
        }
        self.strip_marks(
            thumbnail,
            wanting.contains(&thumbnail.workspace),
            covered,
            shown,
        );
        if let Some(ring) = ringed
            .iter()
            .rposition(|&ringed| ringed == Some(thumbnail.workspace))
        {
            self.overview_strip_ring(thumbnail, origin, radius, ring, shown, shell.desktop.glass);
        }
        if let Some(texture) = &thumbnail.texture {
            self.rounded_texture(
                thumbnail.element,
                thumbnail.frame,
                texture,
                (radius, false),
                shown,
            );
        }
    }

    fn overview_strip(
        &mut self,
        output: &Output,
        overview: &Overview,
        shell: &Shell,
        ringed: &[Option<WorkspaceId>],
        shown: f32,
    ) {
        let wanting: Vec<WorkspaceId> = shell
            .windows
            .iter()
            .filter(|window| window.attention)
            .map(|window| window.workspace)
            .collect();
        let covered: Vec<Covered> = self.blackout.map_or_else(Vec::new, |out| {
            shell
                .windows
                .iter()
                .filter(|window| out.contains(&window.id))
                .map(|window| Covered {
                    workspace: window.workspace,
                    frame: window.frame(),
                    id: window.ids.blackout_picture,
                })
                .collect()
        });
        let origin = self.place.origin.to_f64();
        let accent = meridian_accent::rgba(self.look.accent);
        for thumbnail in overview
            .strip
            .iter()
            .filter(|thumbnail| &thumbnail.output == output && thumbnail.texture.is_some())
        {
            self.paint_strip_thumbnail(
                thumbnail,
                overview,
                shell,
                (&wanting, &covered, ringed),
                (origin, accent, shown),
            );
        }
    }

    fn overview_strip_ring(
        &mut self,
        thumbnail: &WorkspaceThumbnail,
        origin: Point<f64, Logical>,
        radius: f64,
        ring: usize,
        shown: f32,
        glass: bool,
    ) {
        let [r, g, b, _] = meridian_accent::rgba(self.look.accent);
        let reach = Point::from((overview::WORKSPACE_RING, overview::WORKSPACE_RING));
        let area = Rectangle::new(
            thumbnail.frame.loc - origin - reach,
            thumbnail.frame.size + reach.to_size().upscale(2.0),
        );
        let radii = Radii::all(radius + overview::WORKSPACE_RING);
        let dark = self.look.shell_is_dark();
        if glass {
            let (fill, rim) = if ring == 0 {
                (
                    overview::glass_highlight_fill(dark),
                    overview::glass_highlight_rim(dark),
                )
            } else {
                ([r * 0.72, g * 0.72, b * 0.72, 0.72], [r, g, b, 1.0])
            };
            self.shape(
                RoundedRect::new(thumbnail.ring_rim, area, rim, radii, shown)
                    .hollowed([overview::HIGHLIGHT_RIM; 4]),
            );
            self.shape(
                RoundedRect::new(thumbnail.ring, area, fill, radii, shown)
                    .hollowed([overview::WORKSPACE_RING; 4]),
            );
        } else {
            let color = if ring == 0 {
                overview::highlight_color(dark)
            } else {
                [r, g, b, 1.0]
            };
            self.shape(
                RoundedRect::new(thumbnail.ring, area, color, radii, shown)
                    .hollowed([overview::WORKSPACE_RING; 4]),
            );
        }
    }

    fn wallpaper(&mut self, output: &Output, shell: &Shell, bounds: Rectangle<i32, Logical>) {
        let fading = shell.wallpaper_fade.and_then(|fade| fade.alpha(self.now));
        match wallpaper::elements(
            self.renderer,
            &self.assets.wallpaper,
            output,
            &shell.wallpaper.look,
            shell.wallpaper.picture.as_ref(),
            bounds,
            fading,
        ) {
            Ok(elements) => {
                let target = Rectangle::from_size(self.place.output_size(output));
                for mut element in elements {
                    element.geometry = target;
                    if !element.opaque.is_empty() {
                        element.opaque = vec![target];
                    }
                    self.picture(element);
                }
            }
            Err(error) if !error.is_device_lost() => {
                tracing::warn!("cannot draw the wallpaper: {error}");
            }
            Err(_) => {}
        }
    }

    fn layers(&mut self, output: &Output, layers: &[Layer], shell: &Shell) {
        self.layers_parts(output, layers, shell, LayerParts::All);
    }

    fn layers_parts(
        &mut self,
        output: &Output,
        layers: &[Layer],
        shell: &Shell,
        parts: LayerParts,
    ) {
        // Over a fullscreen window the top layer shows faded in with the
        // overview, as far down as the bar is brought in, or whole while a
        // menu of it is open.
        let covered = shell.fullscreen_in_front(output) && !top_menu_open(output);
        let lowered = shell.bar_lowered(output, self.now).filter(|_| covered);
        let map = map_of(output);
        for &layer in layers {
            for surface in &stacked(&map, layer) {
                let namespace = surface.namespace();
                let (alpha, raised) = match lowered {
                    Some(down) if layer == Layer::Top => {
                        let bottom = layer_geometry(surface)
                            .map_or(0, |geometry| geometry.loc.y + geometry.size.h);
                        let raised = ((1.0 - down) * f64::from(bottom)).round() as i32;
                        (shell.layer_shown(namespace, output, self.now), raised)
                    }
                    _ if covered && layer == Layer::Top => {
                        (shell.layer_uncovered(namespace, output, self.now), 0)
                    }
                    _ => (shell.layer_shown(namespace, output, self.now), 0),
                };
                let Some(posing) = self.keys_posing(surface, output, shell) else {
                    continue;
                };
                self.layer_surface(surface, layer, alpha, raised, posing, parts);
            }
        }
    }

    fn keyboard_over_lock(&mut self, output: &Output, shell: &Shell) {
        if self.blackout.is_some() {
            return;
        }
        let map = map_of(output);
        for surface in stacked(&map, Layer::Overlay)
            .iter()
            .filter(|surface| on_screen_keyboard::over_lock(surface))
        {
            let alpha = shell.layer_shown(surface.namespace(), output, self.now);
            if let Some(posing) = self.keys_posing(surface, output, shell) {
                self.layer_surface(surface, Layer::Overlay, alpha, 0, posing, LayerParts::All);
            }
        }
    }

    fn keys_posing(
        &self,
        surface: &LayerSurface,
        output: &Output,
        shell: &Shell,
    ) -> Option<Posing> {
        if surface.namespace() != on_screen_keyboard::NAMESPACE {
            return Some(Posing::default());
        }
        let slid = shell.on_screen_keyboard.slid(surface, output, self.now)?;
        Some(Posing {
            moved: Point::from((slid.x * self.place.scale.x, slid.y * self.place.scale.y)),
            ..Posing::default()
        })
    }

    fn layer_surface(
        &mut self,
        surface: &LayerSurface,
        layer: Layer,
        alpha: f32,
        raised: i32,
        posing: Posing,
        parts: LayerParts,
    ) {
        let Some(geometry) = layer_geometry(surface).filter(|_| alpha > 0.0) else {
            return;
        };
        if self.blackout.is_some() && surface.prompt() {
            if parts != LayerParts::PopupsOnly {
                self.shape(RoundedRect::new(
                    scene::surface_id(surface.wl_surface()),
                    geometry.to_f64(),
                    BLACK,
                    Radii::default(),
                    alpha,
                ));
            }
            return;
        }
        let origin = geometry.loc - Point::from((0, raised));
        let scale = self.place.scale;
        let physical = |at: Point<i32, Logical>| at.to_physical_precise_round(scale).to_f64();
        if parts != LayerParts::SurfacesOnly && !BELOW.contains(&layer) {
            for (popup, offset) in popups_of(surface.wl_surface()) {
                let at = physical(origin + offset);
                self.posed_surface_tree(popup.wl_surface(), at, alpha, posing);
            }
        }
        if parts != LayerParts::PopupsOnly {
            self.posed_surface_tree(surface.wl_surface(), physical(origin), alpha, posing);
        }
    }

    fn window_menus(&mut self, output: &Output, shell: &Shell) {
        let scratchpad_over = shell.scratchpad_over(output);
        let mut higher_frames: Vec<Rectangle<i32, Logical>> = Vec::new();
        for window in shell.windows.iter().rev() {
            if !shell.shows(window) || (scratchpad_over && window.workspace != SCRATCHPAD) {
                continue;
            }
            let Some(offset) = shell.workspaces.window_offset(window, output, self.now) else {
                continue;
            };
            let bent = window.lamp.is_some()
                && window
                    .motion
                    .and_then(|motion| motion.bent(self.now))
                    .is_some();
            let eligible = offset == 0.0
                && shell.workspaces.window_opacity(window, self.now) >= 1.0
                && self.blackout.is_none_or(|out| !out.contains(&window.id))
                && !bent
                && shell.modal_child(window.id).is_none();
            if eligible {
                let popups = popups_of(window.wl_surface());
                if !popups.is_empty() {
                    let mut pose = window.pose(self.now);
                    pose.alpha *= window.opacity;
                    let framing = Framing::new(window, pose, self.live_corner_scale);
                    let posing = window_posing(self.place, &framing);
                    let origin = window.content_origin();
                    for (popup, popup_offset) in popups {
                        let covered_by_higher = popup_bounds(&popup, origin, popup_offset)
                            .is_some_and(|rect| {
                                higher_frames.iter().any(|frame| frame.overlaps(rect))
                            });
                        if covered_by_higher {
                            continue;
                        }
                        let at = (framing.real_content.loc - self.place.origin + popup_offset)
                            .to_physical_precise_round(self.place.scale)
                            .to_f64();
                        self.posed_surface_tree(popup.wl_surface(), at, framing.pose.alpha, posing);
                        self.promoted_popups.push(popup.wl_surface().clone());
                    }
                }
            }
            higher_frames.push(window.frame());
        }
    }

    fn card_layers(&mut self, output: &Output, shell: &Shell, card: &CardShown, cover: f32) {
        let map = map_of(output);
        let area = output_area(output);
        let stretch = Scale::from((
            card.frame.size.w / f64::from(area.size.w.max(1)),
            card.frame.size.h / f64::from(area.size.h.max(1)),
        ));
        let posing = Posing {
            origin: Point::default(),
            stretch,
            moved: self.place.physical(card.frame.loc).to_i32_round().to_f64(),
        };
        let shape = self.place.physical_rect(card.frame);
        let radii = Radii::all(card.radius).scaled(self.place.scale.x);
        let in_place = posing.in_place();
        for &layer in &BELOW {
            for surface in &stacked(&map, layer) {
                let alpha =
                    shell.layer_shown(surface.namespace(), output, self.now) * card.alpha * cover;
                let Some(geometry) = layer_geometry(surface).filter(|_| alpha > 0.0) else {
                    continue;
                };
                let origin = geometry
                    .loc
                    .to_physical_precise_round(self.place.scale)
                    .to_f64();
                let elements = self.tree(surface.wl_surface(), origin, alpha, posing);
                let surface_conversions = conversions(surface.wl_surface(), self.target);
                let simple_corners = self.look.simple_corners;
                self.elements.extend(elements.into_iter().map(|element| {
                    let conversion = surface_conversions
                        .iter()
                        .find(|(id, _)| *id == element.id)
                        .map(|&(_, found)| found);
                    rounded_surface(element, shape, radii, in_place, simple_corners, conversion)
                }));
            }
        }
    }

    fn desktop_menus(&mut self, output: &Output, shell: &Shell) {
        let map = map_of(output);
        for &layer in &BELOW {
            for surface in &stacked(&map, layer) {
                let alpha = shell.layer_shown(surface.namespace(), output, self.now);
                let Some(geometry) = layer_geometry(surface).filter(|_| alpha > 0.0) else {
                    continue;
                };
                let origin = geometry.loc;
                for (popup, offset) in popups_of(surface.wl_surface()) {
                    let at = (origin + offset)
                        .to_physical_precise_round(self.place.scale)
                        .to_f64();
                    self.surface_tree(popup.wl_surface(), at, alpha);
                }
            }
        }
    }

    fn lock(&mut self, output: &Output, locked: Option<&Locked>) -> bool {
        let Some(locked) = locked else {
            return false;
        };
        let shown = locked.shown(self.now);
        let size = self.place.output_size(output);
        if self.blackout.is_some() {
            self.solid(locked.cover, Rectangle::from_size(size), BLACK);
            return true;
        }
        if let Some(surface) = locked.surface_on(output) {
            self.surface_tree(surface, Point::default(), shown);
        }
        let cover = locked.cover_color().map(|channel| channel * shown);
        self.solid(locked.cover, Rectangle::from_size(size), cover);
        shown >= 1.0
    }

    fn cursor(&mut self, cursor: &Cursor, pointer: Point<f64, Logical>) {
        self.cursor_with(cursor, &cursor.shown(), pointer);
    }

    fn cursor_with(
        &mut self,
        cursor: &Cursor,
        image: &cursor::CursorImage,
        pointer: Point<f64, Logical>,
    ) {
        match image {
            cursor::CursorImage::Hidden => {}
            cursor::CursorImage::Surface(surface) => {
                if !surface.is_alive() {
                    return;
                }
                let hotspot = crate::seat::cursor::hotspot(surface);
                let origin = self
                    .place
                    .physical(pointer - hotspot.to_f64())
                    .to_i32_round()
                    .to_f64();
                self.surface_tree(surface, origin, 1.0);
            }
            cursor::CursorImage::Named(icon) => {
                let Some(frame) = cursor.frame(*icon, self.now) else {
                    return;
                };
                self.pixels(
                    &frame.buffer,
                    pointer - frame.hotspot,
                    Some(frame.size),
                    1.0,
                );
            }
        }
    }

    fn drag_icon(&mut self, icon: &DragIcon, pointer: Point<f64, Logical>) {
        let place = self.place;
        let origin = (pointer - place.origin.to_f64() + icon.offset.to_f64())
            .to_physical_precise_round(place.scale)
            .to_f64();
        self.surface_tree(&icon.surface, origin, 1.0);
    }

    fn method_popup(&mut self, surface: &WlSurface, at: Point<i32, Logical>) {
        let place = self.place;
        let origin = (at - place.origin)
            .to_physical_precise_round(place.scale)
            .to_f64();
        self.surface_tree(surface, origin, 1.0);
    }

    fn surfaces(&mut self, window: &mut Window, framing: &Framing) {
        let place = self.place;
        let alpha = framing.pose.alpha;
        let posing = window_posing(place, framing);
        let surface_origin = |offset: Point<i32, Logical>| {
            (framing.real_content.loc - place.origin + offset)
                .to_physical_precise_round(place.scale)
                .to_f64()
        };

        for (popup, offset) in popups_of(window.wl_surface()) {
            if self.promoted_popups.contains(popup.wl_surface()) {
                continue;
            }
            let origin = surface_origin(offset);
            self.posed_surface_tree(popup.wl_surface(), origin, alpha, posing);
        }

        self.titlebar(window, framing);

        let in_place = posing.in_place();
        // A tile whose client has yet to take a smaller size asked of it is
        // cut to that size, not drawn over the tiles beside it.
        let asked = window
            .asked_content()
            .filter(|_| in_place)
            .and_then(|asked| framing.content.intersection(asked.to_f64()));
        let shape = place.physical_rect(asked.unwrap_or(framing.content));
        // A window with glass of its own draws its own shape and shadow.
        let own_shape = !window.gets_shadow() && self.rounded.is_none();
        let radii = if let Some(radius) = self.rounded {
            Radii::all(radius)
        } else if own_shape {
            Radii::default()
        } else if window.decorated && framing.titlebar > 0.0 {
            Radii::bottom(framing.radius())
        } else {
            Radii::all(framing.radius())
        }
        .scaled(place.scale.x);
        let surfaces = self.shaped_tree(
            window.wl_surface(),
            surface_origin(framing.surface_offset),
            alpha,
            posing,
            (!own_shape).then_some((shape, radii)),
        );
        let canvas_shaped = !own_shape && crate::canvas::is_canvas_only(window.wl_surface());
        let conversions = conversions(window.wl_surface(), self.target);
        let own = scene::surface_id(window.wl_surface());
        let content = edges(place.physical_rect(framing.content));
        let clip = edges(shape);
        for element in surfaces {
            if canvas_shaped {
                self.elements.push(element.clipped(clip));
                continue;
            }
            let conversion = conversions
                .iter()
                .find(|(id, _)| *id == element.id)
                .map(|&(_, conversion)| conversion);
            // A surface reaching out of the window, a menu some clients draw
            // on a surface of its own, is not the window's to round or cut;
            // one over most of it is what the client draws its window on, as
            // browsers do, larger than it for a while as it shrinks.
            let reaching_out = element.id != own
                && !lies_within(element.geometry, content)
                && !covers_most(element.geometry, content);
            let radii = if reaching_out {
                Radii::default()
            } else {
                radii
            };
            let element = rounded_surface(
                element,
                shape,
                radii,
                in_place,
                self.look.simple_corners,
                conversion,
            );
            // What a client draws outside its geometry, a shadow or a
            // margin of its own, is not shown.
            self.elements.push(if own_shape || reaching_out {
                element
            } else {
                element.clipped(clip)
            });
        }
    }

    fn titlebar(&mut self, window: &mut Window, framing: &Framing) {
        if window.titlebar_height() == 0
            || framing.real_content.size.w <= 0
            || framing.titlebar <= 0.0
        {
            return;
        }
        let drawn = crate::titlebar::Content {
            width: framing.real_content.size.w,
            title: window.title(),
            active: window.in_use.value(self.now) as f32,
            maximized: window.maximized(),
            can_maximize: !window.no_maximize,
            round: framing.pose.round as f32,
            buttons: window.buttons.map(|button| button.value(self.now) as f32),
        };
        let frame = framing.pose.frame;
        let area = Rectangle::new(frame.loc, (frame.size.w, framing.titlebar).into());
        let bar = Size::from((f64::from(drawn.width), f64::from(crate::titlebar::HEIGHT)));
        let stretch = (area.size.w / bar.w, area.size.h / bar.h);
        let posed = frame != window.frame().to_f64();
        let typesetter = self.typesetter;
        let (paint, title) = window.titlebar.draw(self.look, &drawn, typesetter);
        if let Some((title, color)) = title {
            // Stretched only when posed, so that a title as it is is placed
            // on the pixels it was set for.
            let stretch = if posed { stretch } else { (1.0, 1.0) };
            let at = area.loc + Point::from((title.at.x * stretch.0, title.at.y * stretch.1));
            self.text(&title.text, at, stretch, color, framing.pose.alpha);
        }
        let maximize = if paint.maximized {
            "window-restore-symbolic"
        } else {
            "window-maximize-symbolic"
        };
        let buttons = [
            (paint.close, "window-close-symbolic"),
            (paint.maximize, maximize),
            (paint.minimize, "window-minimize-symbolic"),
        ];
        let pixels = (SYMBOL * self.place.scale.x).ceil() as u32;
        let mut glyphs = [false; 3];
        for ((((center, name), id), glyph), color) in buttons
            .into_iter()
            .zip(&window.ids.buttons)
            .zip(&mut glyphs)
            .zip(paint.symbols)
        {
            let Some(center) = center else {
                continue;
            };
            let Some(icon) = self
                .assets
                .theme_icons
                .icon(&[name], icon::Drawing::square(pixels, self.place.scale.x))
            else {
                *glyph = true;
                continue;
            };
            let middle = Point::<f64, Logical>::from((f64::from(center), bar.h / 2.0));
            let corner = middle - Point::from((SYMBOL / 2.0, SYMBOL / 2.0));
            let at = area.loc - self.place.origin.to_f64()
                + Point::from((corner.x * stretch.0, corner.y * stretch.1));
            self.icon(
                *id,
                icon.texture,
                Rectangle::new(at, (SYMBOL * stretch.0, SYMBOL * stretch.1).into()),
                color,
                framing.pose.alpha,
            );
        }
        let mut paint = paint;
        paint.radius = (self.rounded(f64::from(CORNER_RADIUS)) * framing.pose.round) as f32;
        paint.background = self.target.color(paint.background);
        for colors in [&mut paint.fills, &mut paint.rims, &mut paint.symbols] {
            for color in colors {
                *color = self.target.color(*color);
            }
        }
        self.elements.push(titlebar::titlebar(
            window.ids.titlebar,
            (
                Rectangle::new(area.loc - self.place.origin.to_f64(), area.size),
                self.place.scale,
            ),
            bar,
            &paint,
            glyphs,
            framing.pose.alpha,
        ));
    }
}

fn conversions(root: &WlSurface, target: &Target) -> Vec<(Id, Conversion)> {
    let mut found = Vec::new();
    with_surface_tree_downward(
        root,
        &(),
        |_, _, ()| TraversalAction::DoChildren(()),
        |_, states, ()| {
            let color = *states.cached_state.get::<SurfaceColor>().current();
            if let Some(conversion) = color.conversion(target) {
                found.push((scene::surface_id_of(states), conversion));
            }
        },
        |_, _, ()| true,
    );
    found
}

fn within_corners(
    shape: Rectangle<f64, Physical>,
    radius: f64,
    simple_corners: bool,
) -> Vec<Rectangle<i32, Physical>> {
    let (left, top) = (shape.loc.x.ceil() + 1.0, shape.loc.y.ceil() + 1.0);
    let right = (shape.loc.x + shape.size.w).floor() - 1.0;
    let bottom = (shape.loc.y + shape.size.h).floor() - 1.0;
    let shorter = shape.size.w.min(shape.size.h) / 2.0;
    let radius = radius.clamp(0.0, shorter);
    let span = if simple_corners || radius >= shorter - 0.01 {
        radius
    } else {
        (radius * f64::from(meridian_style::CONTINUOUS)).min(shorter)
    };
    let round = span.ceil();
    let rect = |left: f64, top: f64, right: f64, bottom: f64| {
        (right > left && bottom > top).then(|| {
            Rectangle::new(
                (left as i32, top as i32).into(),
                ((right - left) as i32, (bottom - top) as i32).into(),
            )
        })
    };
    [
        rect(left + round, top, right - round, bottom),
        rect(left, top + round, right, bottom - round),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn window_covers_interior(
    content: Rectangle<f64, Physical>,
    radius: f64,
    simple_corners: bool,
    elements: &[OutputElement],
) -> bool {
    let uncut = within_corners(content, radius, simple_corners);
    if uncut.is_empty() {
        return false;
    }
    let opaque = elements
        .iter()
        .filter(|element| element.alpha >= 1.0 && element.hole.is_none())
        .flat_map(|element| {
            element.area().into_iter().flat_map(move |area| {
                element
                    .opaque
                    .iter()
                    .filter_map(move |&rect| rect.intersection(area))
            })
        });
    Rectangle::subtract_rects_many(uncut, opaque).is_empty()
}

fn frame_covered_by(
    lower: Rectangle<f64, Logical>,
    lower_radius: f64,
    covers: &[(Rectangle<f64, Logical>, f64)],
) -> bool {
    const EPS: f64 = 0.5;
    covers.iter().any(|&(upper, upper_radius)| {
        let l_right = lower.loc.x + lower.size.w;
        let l_bottom = lower.loc.y + lower.size.h;
        let u_right = upper.loc.x + upper.size.w;
        let u_bottom = upper.loc.y + upper.size.h;
        if upper.loc.x > lower.loc.x + EPS
            || upper.loc.y > lower.loc.y + EPS
            || u_right < l_right - EPS
            || u_bottom < l_bottom - EPS
        {
            return false;
        }
        if upper_radius <= lower_radius + EPS {
            return true;
        }
        let near_left = lower.loc.x < upper.loc.x + upper_radius - EPS;
        let near_right = l_right > u_right - upper_radius + EPS;
        let near_top = lower.loc.y < upper.loc.y + upper_radius - EPS;
        let near_bottom = l_bottom > u_bottom - upper_radius + EPS;
        !((near_top || near_bottom) && (near_left || near_right))
    })
}

fn covers_most(surface: Rectangle<i32, Physical>, content: Rectangle<i32, Physical>) -> bool {
    let area = |rect: Rectangle<i32, Physical>| i64::from(rect.size.w) * i64::from(rect.size.h);
    surface
        .intersection(content)
        .is_some_and(|both| 2 * area(both) > area(content))
}

fn lies_within(surface: Rectangle<i32, Physical>, content: Rectangle<i32, Physical>) -> bool {
    Rectangle::new(
        content.loc - Point::from((1, 1)),
        content.size + Size::from((2, 2)),
    )
    .contains_rect(surface)
}

fn window_posing(place: Place, framing: &Framing) -> Posing {
    let real_origin = place
        .physical(framing.real_content.loc.to_f64())
        .to_i32_round();
    let size = framing.real_content.size;
    Posing {
        origin: real_origin.to_f64(),
        stretch: Scale::from((
            framing.content.size.w / f64::from(size.w.max(1)),
            framing.content.size.h / f64::from(size.h.max(1)),
        )),
        moved: (place.physical(framing.content.loc).to_i32_round() - real_origin).to_f64(),
    }
}

pub(crate) fn resolve_popup_rect(
    origin: Point<i32, Logical>,
    offset: Point<i32, Logical>,
    window_geometry: Rectangle<i32, Logical>,
    view: Option<(Point<i32, Logical>, Size<i32, Logical>)>,
    committed_client_geometry: Option<Rectangle<i32, Logical>>,
    client_scale: f64,
) -> Option<Rectangle<i32, Logical>> {
    if window_geometry.size.w > 0 && window_geometry.size.h > 0 {
        return Some(Rectangle::new(
            origin + offset + window_geometry.loc,
            window_geometry.size,
        ));
    }
    if let Some((view_offset, dst)) = view
        && dst.w > 0
        && dst.h > 0
    {
        return Some(Rectangle::new(origin + offset + view_offset, dst));
    }
    let configured = from_client_rect(committed_client_geometry?, client_scale);
    (configured.size.w > 0 && configured.size.h > 0)
        .then_some(Rectangle::new(origin + offset, configured.size))
}

pub(crate) fn popup_bounds(
    popup: &Popup,
    origin: Point<i32, Logical>,
    offset: Point<i32, Logical>,
) -> Option<Rectangle<i32, Logical>> {
    if popup.dismissed() || !scene::is_mapped(popup.wl_surface()) {
        return None;
    }
    resolve_popup_rect(
        origin,
        offset,
        popup.window_geometry(),
        scene::view(popup.wl_surface()).map(|view| (view.offset, view.dst)),
        popup.committed().map(|state| state.geometry),
        client_scale_of(popup.wl_surface()),
    )
}

/// A surface and where its origin is in the layout.
pub type SurfaceHit = (WlSurface, Point<f64, Logical>);

/// Whether a point in the layout falls on one of the window's popups.
pub fn popup_under(window: &Window, point: Point<f64, Logical>) -> Option<SurfaceHit> {
    let geometry = window.geometry();
    let origin = (window.content_origin() - geometry.loc).to_f64();
    let within = point - origin;
    tree_under(window.wl_surface(), within, geometry.loc, false)
        .map(|(surface, location)| (surface, origin + location.to_f64()))
}

/// Whether a point in the layout falls on one of the window's surfaces, and
/// where in it.
pub fn surface_under(window: &Window, point: Point<f64, Logical>) -> Option<SurfaceHit> {
    if let Some(hit) = popup_under(window, point) {
        return Some(hit);
    }
    let geometry = window.geometry();
    let origin = (window.content_origin() - geometry.loc).to_f64();
    let within = point - origin;
    if window.decorated
        && !Rectangle::new(geometry.loc, geometry.size)
            .to_f64()
            .contains(within)
    {
        return None;
    }
    // What its rounding cuts away is not the client's, but its popups may
    // reach over it.
    let rounded_away = window.frame().to_f64().contains(point) && !window.holds(point);
    if rounded_away {
        return None;
    }
    scene::under(window.wl_surface(), within, Point::default())
        .map(|(surface, location)| (surface, origin + location.to_f64()))
}

/// The topmost surface holding `point` of the popups of `root`, which they
/// are placed from `popups_from` in, then, with `own`, of its own tree; and
/// where that surface's origin is, all from the origin of `root`.
pub fn tree_under(
    root: &WlSurface,
    point: Point<f64, Logical>,
    popups_from: Point<i32, Logical>,
    own: bool,
) -> Option<(WlSurface, Point<i32, Logical>)> {
    popups_of(root)
        .into_iter()
        .find_map(|(popup, location)| {
            scene::under(popup.wl_surface(), point, popups_from + location)
        })
        .or_else(|| {
            own.then(|| scene::under(root, point, Point::default()))
                .flatten()
        })
}

fn overview_highlight_shapes(
    (highlight, highlight_rim): (Id, Id),
    frame: Rectangle<f64, Logical>,
    origin: Point<f64, Logical>,
    inner_radius: f64,
    (dark, shown, glass): (bool, f32, bool),
) -> Vec<RoundedRect> {
    let reach = Point::from((overview::HIGHLIGHT, overview::HIGHLIGHT));
    let area = Rectangle::new(
        frame.loc - origin - reach,
        frame.size + reach.to_size().upscale(2.0),
    );
    let radii = Radii::all(inner_radius + overview::HIGHLIGHT);
    if glass {
        vec![
            RoundedRect::new(
                highlight_rim,
                area,
                overview::glass_highlight_rim(dark),
                radii,
                shown,
            )
            .hollowed([overview::HIGHLIGHT_RIM; 4]),
            RoundedRect::new(
                highlight,
                area,
                overview::glass_highlight_fill(dark),
                radii,
                shown,
            )
            .hollowed([overview::HIGHLIGHT; 4]),
        ]
    } else {
        vec![
            RoundedRect::new(
                highlight,
                area,
                overview::highlight_color(dark),
                radii,
                shown,
            )
            .hollowed([overview::HIGHLIGHT; 4]),
        ]
    }
}

fn straight([red, green, blue, alpha]: [f32; 4]) -> [f32; 4] {
    if alpha <= 0.0 {
        return [0.0; 4];
    }
    [red / alpha, green / alpha, blue / alpha, alpha]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(id: Id) -> OutputElement {
        Element::new(
            id,
            Rectangle::new((0, 0).into(), (10, 10).into()),
            Draw::Solid([1.0, 0.0, 0.0, 1.0]),
        )
    }

    #[test]
    fn without_cursor_skips_cursor_and_clamps_drained_or_out_of_range_bounds() {
        let (cursor, window) = (Id::new(), Id::new());
        let mut painted = Painted {
            elements: vec![solid(cursor), solid(window)],
            cursor: 0..1,
            wallpaper: 2,
        };
        let ids: Vec<Id> = painted
            .without_cursor()
            .into_iter()
            .map(|el| el.id)
            .collect();
        assert_eq!(ids, vec![window]);

        painted.elements.clear();
        assert!(painted.without_cursor().is_empty());

        let partial = Painted {
            elements: vec![solid(window), solid(cursor)],
            cursor: 1..4,
            wallpaper: 2,
        };
        let ids: Vec<Id> = partial
            .without_cursor()
            .into_iter()
            .map(|el| el.id)
            .collect();
        assert_eq!(ids, vec![window]);

        let past_end = Painted {
            elements: vec![solid(window)],
            cursor: 3..5,
            wallpaper: 1,
        };
        let ids: Vec<Id> = past_end
            .without_cursor()
            .into_iter()
            .map(|el| el.id)
            .collect();
        assert_eq!(ids, vec![window]);
    }

    #[test]
    fn take_elements_clears_cursor_and_wallpaper_ranges() {
        let (cursor, window) = (Id::new(), Id::new());
        let mut painted = Painted {
            elements: vec![solid(cursor), solid(window)],
            cursor: 0..1,
            wallpaper: 1,
        };
        let taken: Vec<Id> = painted
            .take_elements()
            .into_iter()
            .map(|el| el.id)
            .collect();
        assert_eq!(taken, vec![cursor, window]);
        assert!(painted.elements.is_empty());
        assert_eq!(painted.cursor, 0..0);
        assert_eq!(painted.wallpaper, 0);
        assert!(painted.without_cursor().is_empty());
    }

    #[test]
    fn overview_highlight_is_hollowed_in_glass_and_plain_modes() {
        let (highlight_id, rim_id) = (Id::new(), Id::new());
        let frame = Rectangle::new((120.0, 90.0).into(), (400.0, 300.0).into());
        let scale = Scale::from(2.0);
        for (glass, dark) in [(true, true), (true, false), (false, true), (false, false)] {
            let shapes = overview_highlight_shapes(
                (highlight_id, rim_id),
                frame,
                Point::default(),
                12.0,
                (dark, 1.0, glass),
            );
            assert_eq!(shapes.len(), if glass { 2 } else { 1 });
            for shape in shapes {
                let element = shape.element(scale);
                assert!(
                    element.hole.is_some(),
                    "glass={glass} dark={dark}: overview highlight shape must be hollowed so zero pixels paint over window interior"
                );
                assert!(
                    element.opaque.is_empty(),
                    "glass={glass} dark={dark}: hollowed highlight ring must not register opaque interior rects"
                );
            }
        }
    }

    #[test]
    fn frame_covered_by_suppresses_identical_and_contained_frames_while_respecting_exposed_corners()
    {
        let same = Rectangle::new((100.0, 100.0).into(), (800.0, 600.0).into());
        assert!(frame_covered_by(same, 18.0, &[(same, 18.0)]));

        let maximized = Rectangle::new((0.0, 32.0).into(), (1440.0, 868.0).into());
        assert!(frame_covered_by(same, 18.0, &[(maximized, 0.0)]));
        assert!(frame_covered_by(maximized, 0.0, &[(maximized, 0.0)]));

        // Smaller upper window does not cover a larger lower window.
        let small = Rectangle::new((200.0, 200.0).into(), (400.0, 300.0).into());
        assert!(!frame_covered_by(same, 18.0, &[(small, 18.0)]));

        // Rounded upper window does not hide square corners of an identical lower frame.
        assert!(!frame_covered_by(same, 0.0, &[(same, 24.0)]));

        // Inset square window clearing the upper window's rounded corners is covered.
        let inset = Rectangle::new((130.0, 130.0).into(), (740.0, 540.0).into());
        assert!(frame_covered_by(inset, 0.0, &[(same, 24.0)]));
    }

    #[test]
    fn window_covers_interior_requires_full_uncut_opaque_coverage() {
        let content = Rectangle::new((200.0, 100.0).into(), (500.0, 300.0).into());
        let opaque_el = |rect: Rectangle<i32, Physical>| {
            let mut el = Element::new(Id::new(), rect, Draw::Solid([0.2, 0.2, 0.2, 1.0]));
            el.opaque = vec![rect];
            el
        };

        // Full opaque window (with rounded corners excluded) covers its uncut interior.
        let mut full = Element::new(
            Id::new(),
            Rectangle::new((200, 100).into(), (500, 300).into()),
            Draw::Solid([0.2, 0.2, 0.2, 1.0]),
        );
        full.opaque = within_corners(content, 18.0, false);
        assert!(window_covers_interior(content, 18.0, false, &[full]));

        // Split opaque regions tiling the whole interior cover it.
        let left_half = opaque_el(Rectangle::new((200, 100).into(), (220, 300).into()));
        let right_half = opaque_el(Rectangle::new((420, 100).into(), (280, 300).into()));
        assert!(window_covers_interior(
            content,
            18.0,
            false,
            &[left_half, right_half.clone()],
        ));

        // Translucent App Glass sidebar leaving 44% uncovered fails even though body is 56%.
        assert!(!window_covers_interior(content, 18.0, false, &[right_half]));

        // Disjoint top and bottom strips leaving a transparent gap are not merged.
        let top_strip = opaque_el(Rectangle::new((200, 100).into(), (500, 120).into()));
        let bottom_strip = opaque_el(Rectangle::new((200, 280).into(), (500, 120).into()));
        assert!(!window_covers_interior(
            content,
            18.0,
            false,
            &[top_strip, bottom_strip],
        ));

        // Clipped element whose opaque rect exceeds its clip only covers the clipped area.
        let mut clipped = opaque_el(Rectangle::new((200, 100).into(), (500, 300).into()));
        clipped.clip = Some(Rectangle::new((420, 100).into(), (280, 300).into()));
        assert!(!window_covers_interior(content, 18.0, false, &[clipped]));

        // Degenerate content with empty uncut interior does not vacuously cover.
        let tiny = Rectangle::new((0.0, 0.0).into(), (2.0, 2.0).into());
        assert!(!window_covers_interior(tiny, 0.0, false, &[]));
    }
}
