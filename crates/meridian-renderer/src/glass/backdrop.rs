//! What is behind one glass surface on one output: drawn again on its own
//! where it changed, and blurred again only then.

use std::rc::Rc;

use drm_fourcc::DrmFourcc;
use meridian_vulkan::{Renderer, Texture, VulkanError};

use super::chain::Chain;
use crate::{
    OutputElement,
    geometry::{Buffer, Physical, Point, Rectangle, Size, Transform},
    gpu,
    scene::{self, History, Tracker},
};

pub(super) const HALVED_FROM: u32 = 4;

#[derive(Debug)]
pub struct Backdrop {
    /// Where on the output it is, in its pixels.
    pub area: Rectangle<i32, Physical>,
    /// How many times it is halved, and how far each pass spreads.
    pub halvings: u32,
    pub spread: f32,
    damage: Tracker<Texture>,
    behind: Texture,
    behind_history: Rc<History>,
    drawn: bool,
    chain: Option<Chain>,
    /// Changes each time the blur does.
    pub history: Rc<History>,
}

impl Backdrop {
    /// A backdrop of `area`, blurred by `halvings` halvings each spreading
    /// `spread` of its usual reach.
    ///
    /// # Errors
    /// When the GPU has no memory for its pictures.
    pub fn new(
        renderer: &mut Renderer,
        area: Rectangle<i32, Physical>,
        (halvings, spread): (u32, f32),
    ) -> Result<Self, VulkanError> {
        Self::with_format(renderer, area, (halvings, spread), DrmFourcc::Abgr8888)
    }

    /// As [`Self::new`], allocating the unblurred backdrop in `fourcc` (for
    /// example FP16 for HDR displays to avoid 8-bit banding).
    ///
    /// # Errors
    /// When the GPU has no memory for its pictures.
    pub fn with_format(
        renderer: &mut Renderer,
        area: Rectangle<i32, Physical>,
        (halvings, spread): (u32, f32),
        fourcc: DrmFourcc,
    ) -> Result<Self, VulkanError> {
        Ok(Self {
            area,
            halvings,
            spread,
            damage: Tracker::default(),
            behind: gpu::texture_of(
                renderer,
                "glass backdrop",
                fourcc,
                (area.size.w, area.size.h),
            )?,
            behind_history: Rc::new(History::default()),
            drawn: false,
            chain: if halvings == 0 && spread <= 0.0 {
                None
            } else {
                Some(Chain::new(
                    renderer,
                    area.size,
                    halvings,
                    spread,
                    halvings < HALVED_FROM,
                )?)
            },
            history: Rc::new(History::default()),
        })
    }

    /// The same, drawn into a texture `size` large and halved `halvings`
    /// times, to be measured.
    ///
    /// # Errors
    /// When the GPU has no memory for its pictures.
    pub fn halved(
        renderer: &mut Renderer,
        area: Rectangle<i32, Physical>,
        size: Size<i32, Physical>,
        halvings: u32,
    ) -> Result<Self, VulkanError> {
        let size = Size::from((size.w.max(1), size.h.max(1)));
        Ok(Self {
            area,
            halvings,
            spread: 0.0,
            damage: Tracker::default(),
            behind: gpu::texture(renderer, "gauge backdrop", (size.w, size.h))?,
            behind_history: Rc::new(History::default()),
            drawn: false,
            chain: Some(Chain::halving(renderer, size, halvings)?),
            history: Rc::new(History::default()),
        })
    }

    /// Moves it to `area`, as large as it is: what is behind is drawn and
    /// blurred again whole at the next update, into the textures it has.
    pub fn move_to(&mut self, area: Rectangle<i32, Physical>) {
        debug_assert_eq!(area.size, self.area.size, "a backdrop keeps its size");
        self.area = area;
        self.damage = Tracker::default();
        self.drawn = false;
    }

    /// Draws what changed of what is `below` the glass within `within`, and
    /// blurs it again if anything did: whether it did.
    ///
    /// # Errors
    /// When the GPU has no memory for what it draws into, or fails.
    pub fn update(
        &mut self,
        renderer: &mut Renderer,
        below: &[OutputElement],
        within: Rectangle<i32, Physical>,
        clear: [f32; 4],
    ) -> Result<bool, VulkanError> {
        let area = self.area;
        let Some(within) = within.intersection(area) else {
            return Ok(false);
        };
        let offset = Point::from((-area.loc.x, -area.loc.y));
        let below: Vec<OutputElement> = below
            .iter()
            .filter(|element| element.area().is_some_and(|bounds| bounds.overlaps(within)))
            .map(|element| element.clone().clipped(within).moved(offset))
            .collect();
        let age = usize::from(self.drawn);
        self.drawn = false;
        let drawn = self.damage.frame(below, self.area.size, age, clear);
        if drawn.is_empty() {
            self.drawn = true;
            return Ok(false);
        }
        let mut frame = renderer.frame(&self.behind, self.behind.size())?;
        scene::draw(&mut frame, &drawn, self.area.size, Transform::Normal, clear)?;
        frame.record()?;
        let blurred = if let Some(chain) = &mut self.chain {
            let (bw, bh) = self.behind.size();
            let behind_size = Size::from((bw.cast_signed(), bh.cast_signed()));
            let behind_damage: Vec<_> = drawn
                .damage
                .iter()
                .filter_map(|&rect| {
                    scene::scale_rect(rect, self.area.size, behind_size).map(|(scaled, _)| scaled)
                })
                .collect();
            chain.blur(renderer, &self.behind, &behind_damage)?
        } else {
            drawn.damage.clone()
        };
        self.drawn = true;
        self.behind_history
            .changed(buffer_rects(drawn.damage.iter().copied()));
        self.history.changed(buffer_rects(blurred));
        Ok(true)
    }

    /// What is behind the glass before blurring, in physical pixels over
    /// `self.area`, and its change history.
    pub fn behind(&self) -> (&Texture, &Rc<History>) {
        (&self.behind, &self.behind_history)
    }

    /// The blur, in light, as large as the area, or half as large from
    /// `HALVED_FROM` halvings. For a clear optical lens (`halvings == 0`
    /// and `spread <= 0.0`), returns the unblurred gamma-encoded backdrop
    /// directly without allocating a blur chain.
    pub fn blurred(&self) -> &Texture {
        self.chain.as_ref().map_or(&self.behind, Chain::blurred)
    }

    /// Its smallest halving, in light, or the unblurred backdrop when no
    /// blur chain was allocated.
    pub fn smallest(&self) -> &Texture {
        self.chain.as_ref().map_or(&self.behind, Chain::smallest)
    }
}

fn buffer_rects(
    rects: impl IntoIterator<Item = Rectangle<i32, Physical>>,
) -> Vec<Rectangle<i32, Buffer>> {
    rects
        .into_iter()
        .map(|rect| {
            Rectangle::new(
                (rect.loc.x, rect.loc.y).into(),
                (rect.size.w, rect.size.h).into(),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        gpu::testing::Gpu,
        scene::{Draw, Element, Id},
    };

    #[test]
    fn changes_outside_within_do_not_redraw_or_reblur_backdrop() {
        let mut gpu = Gpu::any().expect("a GPU");
        let area = Rectangle::new((0, 0).into(), (128, 128).into());
        let needed = Rectangle::new((0, 0).into(), (128, 64).into());
        let mut backdrop = Backdrop::new(&mut gpu.renderer, area, (2, 1.0)).expect("backdrop");
        let bg = Element::new(Id::new(), area, Draw::Solid([0.1, 0.2, 0.3, 1.0]));
        let window_id = Id::new();
        let win_a = Element::new(
            window_id,
            Rectangle::new((0, 80).into(), (128, 48).into()),
            Draw::Solid([1.0, 0.0, 0.0, 1.0]),
        );
        assert!(
            backdrop
                .update(&mut gpu.renderer, &[win_a, bg.clone()], needed, [0.0; 4])
                .expect("first update")
        );

        // Window changes inside unused SLACK margin (y=80..128, outside needed y=0..64).
        let win_b = Element::new(
            window_id,
            Rectangle::new((0, 80).into(), (128, 48).into()),
            Draw::Solid([0.0, 1.0, 0.0, 1.0]),
        );
        assert!(
            !backdrop
                .update(
                    &mut gpu.renderer,
                    &[win_b.clone(), bg.clone()],
                    needed,
                    [0.0; 4]
                )
                .expect("slack-only change skipped")
        );

        // Once needed expands to cover y=0..96, the backdrop updates for the newly exposed strip.
        let grown = Rectangle::new((0, 0).into(), (128, 96).into());
        assert!(
            backdrop
                .update(&mut gpu.renderer, &[win_b, bg], grown, [0.0; 4])
                .expect("growth into slack updates")
        );
    }

    #[test]
    fn fp16_backdrop_allocates_half_float_and_preserves_sub_8bit_steps() {
        let mut gpu = Gpu::any().expect("a GPU");
        let area = Rectangle::new((0, 0).into(), (32, 32).into());
        let mut backdrop =
            Backdrop::with_format(&mut gpu.renderer, area, (1, 1.0), DrmFourcc::Abgr16161616f)
                .expect("FP16 backdrop");
        assert_eq!(
            backdrop.behind().0.format().fourcc,
            DrmFourcc::Abgr16161616f as u32
        );
        let fine = 0.002_f32;
        let bg = Element::new(Id::new(), area, Draw::Solid([fine, fine, fine, 1.0]));
        assert!(
            backdrop
                .update(&mut gpu.renderer, &[bg], area, [0.0; 4])
                .expect("FP16 update")
        );
        let pixel = gpu
            .renderer
            .read_halves(
                backdrop.behind().0,
                meridian_vulkan::Region {
                    x: 16,
                    y: 16,
                    width: 1,
                    height: 1,
                },
            )
            .expect("readback")
            .halves()
            .expect("halves")[0];
        assert!(
            (pixel[0] - fine).abs() < 0.0005,
            "FP16 backdrop quantized sub-8-bit value {fine}: got {pixel:?}"
        );
    }

    #[test]
    fn dual_kawase_reach_prevents_slack_clear_color_bleeding_into_glass() {
        let mut gpu = Gpu::any().expect("a GPU");
        let halvings = 4;
        let spread = 1.0_f32;
        let bounds = Rectangle::new((160, 160).into(), (64, 64).into());
        let needed = crate::glass::grown(bounds, crate::glass::reach(halvings, spread));
        let area = crate::glass::grown(needed, crate::glass::SLACK);
        let mut backdrop =
            Backdrop::new(&mut gpu.renderer, area, (halvings, spread)).expect("backdrop");
        let green = Element::new(Id::new(), area, Draw::Solid([0.0, 1.0, 0.0, 1.0]));
        let magenta = [1.0, 0.0, 1.0, 1.0];
        assert!(
            backdrop
                .update(&mut gpu.renderer, &[green], needed, magenta)
                .expect("update")
        );
        let blurred = backdrop.blurred();
        let (bw, bh) = blurred.size();
        // Sample the blurred edge right inside `bounds` (halved texture at halvings >= 4).
        let x = ((bounds.loc.x - area.loc.x) * bw.cast_signed() / area.size.w).cast_unsigned();
        let y = ((bounds.loc.y - area.loc.y) * bh.cast_signed() / area.size.h).cast_unsigned();
        let edge = gpu
            .renderer
            .read_halves(
                blurred,
                meridian_vulkan::Region {
                    x,
                    y,
                    width: 1,
                    height: 1,
                },
            )
            .expect("readback")
            .halves()
            .expect("halves")[0];
        assert!(
            edge[0] < 1e-3 && edge[2] < 1e-3,
            "clear color bled from slack border into glass edge: {edge:?}"
        );
    }

    #[test]
    fn clear_backdrop_skips_blur_chain_and_preserves_sharp_pixels() {
        let mut gpu = Gpu::any().expect("a GPU");
        let area = Rectangle::new((0, 0).into(), (64, 32).into());
        let mut backdrop = Backdrop::new(&mut gpu.renderer, area, (0, 0.0)).expect("clear");
        assert!(std::ptr::eq(backdrop.blurred(), backdrop.behind().0));
        assert!(std::ptr::eq(backdrop.smallest(), backdrop.behind().0));

        let left = Element::new(
            Id::new(),
            Rectangle::new((0, 0).into(), (32, 32).into()),
            Draw::Solid([1.0, 0.0, 0.0, 1.0]),
        );
        let right = Element::new(
            Id::new(),
            Rectangle::new((32, 0).into(), (32, 32).into()),
            Draw::Solid([0.0, 0.0, 1.0, 1.0]),
        );
        assert!(
            backdrop
                .update(&mut gpu.renderer, &[left, right], area, [0.0; 4])
                .expect("clear update")
        );
        let seam = gpu
            .renderer
            .read(
                backdrop.blurred(),
                meridian_vulkan::Region {
                    x: 31,
                    y: 16,
                    width: 2,
                    height: 1,
                },
            )
            .and_then(|readback| readback.rgba())
            .expect("readback");
        assert!(
            seam[0] > 240 && seam[2] < 15,
            "left pixel blurred across seam: {:?}",
            &seam[0..4]
        );
        assert!(
            seam[4] < 15 && seam[6] > 240,
            "right pixel blurred across seam: {:?}",
            &seam[4..8]
        );
    }
}
