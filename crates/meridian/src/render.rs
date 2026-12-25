//! What an output shows, as scene elements, topmost first.

pub mod glass;
mod hit;
pub mod lamp;
mod layers;
pub mod loupe;
mod output;
mod overlays;
mod overview;
pub mod shadow;
pub mod snapshot;
pub mod stream;
pub mod titlebar;
pub mod wallpaper;
mod window;

pub(crate) use hit::popup_bounds;
#[cfg(test)]
pub(crate) use hit::resolve_popup_rect;
pub use hit::{SurfaceHit, surface_under, tree_under};
pub use meridian_renderer::{OutputElement, canvas, face, icon, raster, rounded, target, text};
pub use output::output_elements;

use std::{ops::Range, time::Instant};

use meridian_vulkan::{Renderer, Texture};
use wayland_server::protocol::wl_surface::WlSurface;

#[cfg(test)]
use self::overview::overview_highlight_shapes;
#[cfg(test)]
use self::window::{frame_covered_by, window_covers_interior};
use self::{
    rounded::{Radii, RoundedRect, shaped},
    shadow::{Shadows, SliceIds},
    target::Target,
    wallpaper::Uploaded,
    window::within_corners,
};
use crate::{
    color::{Conversion, management::SurfaceColor},
    compositor::{TraversalAction, with_surface_tree_downward},
    cursor,
    geometry::{Logical, Physical, Point, Rectangle, Scale, Size, Transform},
    outputs::Output,
    scene::{self, Draw, Element, Id, Pixels, Sampled},
    settings::Look,
    shell::output_area,
    state::Shell,
    typeset::{Text, Typesetter},
    window::WindowId,
};

const DIM: f32 = 0.3;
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

struct PendingLamp {
    window: WindowId,
    range: Range<usize>,
    layout: lamp::LampLayout,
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
    pending_lamps: Vec<PendingLamp>,
    blackout: Option<&'a [WindowId]>,
    rounded: Option<f64>,
    corner_scale: f32,
    live_corner_scale: Option<f32>,
    covered_frames: Vec<(Rectangle<f64, Logical>, f64)>,
    promoted_popups: Vec<WlSurface>,
    placed_glyphs: Vec<text::Placed>,
    panel_polarities: Option<&'a crate::glass::PanelPolarities>,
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
            pending_lamps: Vec::new(),
            blackout: None,
            rounded: None,
            corner_scale: look.corner_scale,
            live_corner_scale: None,
            covered_frames: Vec::new(),
            promoted_popups: Vec::new(),
            placed_glyphs: Vec::new(),
            panel_polarities: None,
        }
    }

    pub(super) fn adaptive_glass(&self, id: Id) -> crate::glass::CardGlass {
        let polarity = self.panel_polarities.map_or_else(
            || if self.look.shell_is_dark() { 0.0 } else { 1.0 },
            |polarities| polarities.polarity(id, self.look, self.now),
        );
        crate::glass::CardGlass::adaptive(self.look, polarity)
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
        self.text_with_shadow(text, at, stretch, color, false, alpha);
    }

    fn text_on_glass(
        &mut self,
        text: &Text,
        at: Point<f64, Logical>,
        stretch: (f64, f64),
        color: [f32; 4],
        alpha: f32,
    ) {
        self.text_with_shadow(text, at, stretch, color, true, alpha);
    }

    fn text_with_shadow(
        &mut self,
        text: &Text,
        at: Point<f64, Logical>,
        stretch: (f64, f64),
        color: [f32; 4],
        on_glass: bool,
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
        let straight_color = straight(color);
        self.placed_glyphs.clear();
        for run in &text.runs {
            let glyphs = text::Run {
                foreground: straight_color,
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
                Ok((more, _)) => self.placed_glyphs.extend(more),
                Err(error) if !error.is_device_lost() => {
                    tracing::warn!("cannot place a title's glyphs: {error}");
                }
                Err(_) => {}
            }
        }
        let shadow = on_glass
            .then(|| {
                meridian_renderer::ink_shadow::InkShadow::for_ink(
                    straight_color,
                    across.min(down),
                    self.target,
                )
            })
            .flatten();
        let color = self.target.color(color);
        let mut pieces = text.pieces.borrow_mut();
        let first = self.elements.len();
        meridian_renderer::ink_shadow::drawn_text(
            &self.placed_glyphs,
            color,
            shadow,
            &mut pieces,
            &mut self.elements,
        );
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

    fn icon_on_glass(
        &mut self,
        id: Id,
        texture: Texture,
        area: Rectangle<f64, Logical>,
        color: [f32; 4],
        alpha: f32,
    ) {
        let scale = self.place.scale.x.min(self.place.scale.y);
        let shadow =
            meridian_renderer::ink_shadow::InkShadow::for_ink(straight(color), scale, self.target);
        let color = self.target.color(color);
        self.elements.push(titlebar::icon_with_shadow(
            id,
            texture,
            (area, self.place.scale),
            color,
            shadow,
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

fn straight([red, green, blue, alpha]: [f32; 4]) -> [f32; 4] {
    if alpha <= 0.0 {
        return [0.0; 4];
    }
    [red / alpha, green / alpha, blue / alpha, alpha]
}

#[cfg(test)]
mod tests;
