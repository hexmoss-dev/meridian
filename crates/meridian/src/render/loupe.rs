//! The loupe a color is picked through: the pixels around the pointer,
//! each drawn large and square, the one picked ringed, in a rounded frame
//! beside the pointer. And the one over text a finger selects: the text
//! there larger in a pill with a card's rim and shadow.

use meridian_kms::drm::buffer::DrmFourcc;
use meridian_renderer::glass::pane::{Bend, Contrast, Optics, Placed, pane_params_in};
use meridian_vulkan::{Renderer, Texture, VulkanError};

use super::{
    Assets, CardIds, OutputElement,
    rounded::{Radii, RoundedRect, shaped},
    shadow::Cast,
    target::Target,
    whole,
};
use crate::{
    color::NamedPrimaries,
    geometry::{Logical, Physical, Point, Rectangle, Scale, Size, Transform},
    glass::CardGlass,
    renderer::{
        self,
        programs::{glass, loupe, loupe_converted},
    },
    scene::{self, Draw, Element, Id, Input},
    settings::Look,
    text_loupe::View,
};

const TEXELS: i32 = 11;
const ZOOM: i32 = 12;
const RADIUS: f64 = 20.0;
const GAP: f64 = 24.0;

/// The loupe for a pointer on the pixel `picked` of an output `output_size`
/// large, shown at `scale` in `target`, over SDR-mapped `elements`, the
/// cursor left out: none where nothing could be drawn.
pub fn element(
    renderer: &mut Renderer,
    elements: &[OutputElement],
    picked: Point<i32, Physical>,
    output_size: Size<i32, Physical>,
    scale: Scale<f64>,
    target: &Target,
) -> Option<OutputElement> {
    let around = Rectangle::new(
        picked - Point::from((TEXELS / 2, TEXELS / 2)),
        Size::from((TEXELS, TEXELS)),
    );
    let texture = pixels_around(renderer, elements, around, DrmFourcc::Abgr8888)
        .inspect_err(|error| {
            if !error.is_device_lost() {
                tracing::warn!("no loupe: {error}");
            }
        })
        .ok()?;
    let side = f64::from(TEXELS * ZOOM) * scale.x;
    let gap = GAP * scale.x;
    let output = output_size.to_f64();
    let picked = picked.to_f64();
    // Down and right of the pointer, or the other way where it would leave
    // the output.
    let along = |at: f64, room: f64| {
        if at + gap + side <= room {
            at + gap
        } else {
            (at - gap - side).max(0.0)
        }
    };
    let geometry = Rectangle::new(
        Point::from((along(picked.x, output.w), along(picked.y, output.h))),
        Size::from((side, side)),
    )
    .to_i32_round();
    let shown = geometry.size.to_f64();
    let texels = [TEXELS as f32, TEXELS as f32];
    let extent = [shown.w as f32, shown.h as f32];
    let radius = (RADIUS * scale.x) as f32;
    let input = Input::Texture(whole(&texture));
    let draw = match target.sdr {
        Some(conversion) => Draw::effect(
            &loupe_converted::SHADER,
            &loupe_converted::Params {
                texels,
                size: extent,
                radius,
                tf: conversion.transfer.0,
                tf_power: conversion.transfer.1,
                source_lum: conversion.source,
                output_lum: conversion.output,
                output_luma: conversion.output_luma,
                to_output: conversion.to_output(),
            },
            input,
        ),
        None => Draw::effect(
            &loupe::SHADER,
            &loupe::Params {
                texels,
                size: extent,
                radius,
            },
            input,
        ),
    };
    // Drawn anew each frame, as what is under the pointer and where it is
    // change.
    Some(Element::new(Id::new(), geometry, draw))
}

/// The loupe over text as `view` has it, on an output whose layout starts
/// at `origin`, shown at `scale` in `target`, over what `elements` draw,
/// the cursor left out, frontmost first: with `optics` set, a clear optical
/// glass lens with edge bevel refraction and an optical rim; otherwise a card
/// rim over the magnified text, and in both cases its drop shadow. None where
/// nothing could be drawn.
#[expect(
    clippy::too_many_arguments,
    reason = "what the loupe shows, where, and in what look"
)]
pub fn text_elements(
    renderer: &mut Renderer,
    assets: &Assets,
    elements: &[OutputElement],
    view: View,
    ids: &CardIds,
    (origin, scale): (Point<i32, Logical>, Scale<f64>),
    target: &Target,
    look: &Look,
    optics: Option<Optics>,
) -> Option<Vec<OutputElement>> {
    let local =
        |rect: Rectangle<f64, Logical>| Rectangle::new(rect.loc - origin.to_f64(), rect.size);
    let around = local(view.source).to_physical(scale).to_i32_round();
    let fourcc = if *target == Target::SDR {
        DrmFourcc::Abgr8888
    } else {
        DrmFourcc::Abgr16161616f
    };
    let texture = pixels_around(renderer, elements, around, fourcc)
        .inspect_err(|error| {
            if !error.is_device_lost() {
                tracing::warn!("no loupe over the text: {error}");
            }
        })
        .ok()?;
    let pill = local(view.pill);
    let radius = pill.size.h / 2.0;
    let dst = pill.to_physical_precise_round(scale);
    let mut shown = Vec::new();
    if let Some(optics) = optics {
        shown.push(optical_pill(
            ids.fill,
            &texture,
            (pill, dst, radius),
            (scale, view.alpha),
            (target, look, optics),
        ));
    } else {
        let radii = Radii::all(radius);
        let card = CardGlass::for_look(look);
        let mut rim =
            RoundedRect::new(ids.rim, pill, card.plain_rim, radii, view.alpha).hollowed([1.0; 4]);
        rim.recolor(|color| target.color(color));
        shown.push(rim.element(scale));
        let mut text = Element::new(
            ids.fill,
            dst,
            shaped(
                whole(&texture),
                dst,
                Some((pill.to_physical(scale), radii.scaled(scale.x))),
                None,
            ),
        );
        text.alpha = view.alpha;
        shown.push(text);
    }
    shown.extend(assets.shadows.elements(
        renderer,
        &ids.shadow,
        Cast::Card {
            radius: radius.round() as i32,
        },
        view.pill,
        1.0,
        (origin, scale),
        view.alpha,
    ));
    Some(shown)
}

fn optical_pill(
    id: Id,
    texture: &Texture,
    (pill, dst, radius): (Rectangle<f64, Logical>, Rectangle<i32, Physical>, f64),
    (scale, alpha): (Scale<f64>, f32),
    (target, look, optics): (&Target, &Look, Optics),
) -> OutputElement {
    let pill_phys = pill.to_physical(scale);
    let radii = [radius * scale.x; 4];
    let placed = Placed {
        rect: pill_phys,
        radii,
        opacity: alpha,
        fade: 0.0,
        scale: scale.x,
        at_edge: [false; 4],
    };
    let (bezel, bend) = placed.bevel(optics.refraction as f32, optics.bend);
    let origin = pill_phys.loc - dst.loc.to_f64();
    let contrast = if look.dark {
        Contrast::Dark
    } else {
        Contrast::Light
    };
    let bt2020 = target.description.named == Some(NamedPrimaries::Bt2020)
        || target.description.primaries == NamedPrimaries::Bt2020.primaries();
    let params = glass::Params {
        bezel: bezel as f32,
        bend: bend as f32,
        runs_on: [0.0; 4],
        upright: 0.0,
        bends_outward: if optics.bend == Bend::Outward {
            1.0
        } else {
            0.0
        },
        scale: scale.x.max(1.0) as f32,
        rimmed: 1.0,
        lens: 1.0,
        ..pane_params_in(
            dst.size.to_f64(),
            (origin.x, origin.y),
            (pill_phys.size.w, pill_phys.size.h),
            (radii, 0.0),
            contrast,
            optics.clarity as f32,
            target.white(),
            bt2020,
        )
    };
    let mut element = Element::new(
        id,
        dst,
        Draw::effect(&glass::SHADER, &params, Input::Texture(whole(texture))),
    );
    element.alpha = alpha;
    element
}

fn pixels_around(
    renderer: &mut Renderer,
    elements: &[OutputElement],
    around: Rectangle<i32, Physical>,
    fourcc: DrmFourcc,
) -> Result<Texture, VulkanError> {
    let offset = Point::from((-around.loc.x, -around.loc.y));
    let shown: Vec<OutputElement> = elements
        .iter()
        .map(|element| element.clone().moved(offset))
        .collect();
    let texture = renderer::texture_of(renderer, "loupe", fourcc, (around.size.w, around.size.h))?;
    scene::draw_into(
        renderer,
        &texture,
        shown,
        around.size,
        Transform::Normal,
        [0.0, 0.0, 0.0, 1.0],
    )?;
    Ok(texture)
}
