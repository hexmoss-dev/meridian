use meridian_canvas::NodeId;

use crate::{
    OutputElement,
    geometry::{Physical, Point, Rectangle},
    scene::Draw,
};

use super::{
    super::{
        layer::{self, Look},
        surface::runs,
        transform::{Resize, Turn},
    },
    Building,
    groups::glass_run_key,
};

pub(super) struct GroupComposite {
    pub id: NodeId,
    pub bounds: Rectangle<i32, Physical>,
    pub tiled: Option<(Point<i32, Physical>, Option<layer::Source>)>,
    pub moved: (Option<Resize>, Option<Turn>),
    pub opacity: f32,
    pub has_glass: bool,
}

impl Building<'_, '_> {
    pub(super) fn composite_group(
        &mut self,
        composite: &GroupComposite,
        look: &Look,
        group_drawn: Vec<OutputElement>,
        stuck: Vec<OutputElement>,
        drawn: &mut Vec<OutputElement>,
    ) {
        // Glass blurs what is under it, which a picture of the group that
        // held what is over it too would hide: what is in it is pictured in
        // runs, each pane between what is under it and what is over it,
        // faded and cut square with the group. Its shadows are cast from
        // the lowest run that draws anything.
        let has_glass = !self.glass_ids.is_empty();
        let runs = runs(group_drawn, |element| {
            has_glass && self.glass_ids.contains(&element.id)
        });
        let casting = runs.iter().position(|(inner, _)| !inner.is_empty());
        let keyed_runs = composite.has_glass
            || runs.len() > 1
            || runs.first().is_some_and(|(_, pane)| pane.is_some());
        self.rasterize();
        let mut prev_pane = None;
        for (run, (mut inner, pane)) in runs.into_iter().enumerate() {
            let next_pane = pane.as_ref().map(|el| el.id);
            let run_key = if keyed_runs {
                glass_run_key(prev_pane, next_pane)
            } else {
                0
            };
            prev_pane = next_pane;
            let inner_len = inner.len();
            inner.reverse();
            let run_look = if Some(run) == casting {
                look.clone()
            } else {
                Look {
                    shadows: Vec::new(),
                    ..look.clone()
                }
            };
            let run_tiled = composite.tiled.map(|(origin, source)| {
                let tagged = source.map(|src| layer::Source {
                    run_tag: keyed_runs.then_some(run_key),
                    ..src
                });
                (origin, tagged)
            });
            let pictured_len = if let Some(direct) =
                direct_shadow_run(&inner, &run_look, run_tiled.is_some(), composite)
            {
                drawn.push(direct);
                1
            } else {
                let pictured_run = self.picture(
                    (composite.id, run_key),
                    inner,
                    &run_look,
                    run_tiled.as_ref(),
                    composite.bounds,
                    composite.moved,
                );
                let len = pictured_run.len();
                drawn.extend(pictured_run);
                len
            };
            if let Some(mut pane) = pane {
                if let Some(glass_pane) = self.glass.iter_mut().find(|g| g.id == pane.id)
                    && glass_pane.skip_below > 0
                {
                    glass_pane.skip_below = if inner_len == glass_pane.skip_below {
                        pictured_len
                    } else {
                        0
                    };
                }
                pane.alpha *= composite.opacity;
                if let Some(resize) = composite.moved.0 {
                    pane.geometry = resize.physical(pane.geometry);
                }
                if let Some(turn) = composite.moved.1 {
                    pane.compose_rotation(turn.rotation());
                }
                drawn.push(pane);
            }
        }
        drawn.extend(stuck);
    }

    fn picture(
        &mut self,
        (id, run): (NodeId, u64),
        inner: Vec<OutputElement>,
        look: &Look,
        tiled: Option<&(Point<i32, Physical>, Option<layer::Source>)>,
        bounds: Rectangle<i32, Physical>,
        (resize, turn): (Option<Resize>, Option<Turn>),
    ) -> Vec<OutputElement> {
        let layer = self.layers.of(id, run, self.painting.now);
        let elements = match tiled {
            Some(&(origin, source)) => {
                layer.tiled(self.renderer, &inner, look, (origin, bounds), source)
            }
            None => layer.elements(
                self.renderer,
                inner,
                look,
                (bounds, resize.is_some() || turn.is_some()),
                "group picture",
            ),
        };
        match elements {
            Ok(mut elements) => {
                elements.reverse();
                if let Some(resize) = resize {
                    for element in &mut elements {
                        element.geometry = resize.physical(element.geometry);
                        super::super::surface::clamp_stretched_src(element);
                    }
                }
                match turn {
                    Some(turn) => elements
                        .into_iter()
                        .map(|element| turn.of(element))
                        .collect(),
                    None => elements,
                }
            }
            Err(error) => {
                tracing::warn!("cannot draw a canvas group on its own: {error}");
                Vec::new()
            }
        }
    }
}

fn direct_shadow_run(
    inner: &[OutputElement],
    look: &Look,
    tiled: bool,
    composite: &GroupComposite,
) -> Option<OutputElement> {
    if tiled || !look.plain() || inner.len() != 1 {
        return None;
    }
    let element = &inner[0];
    if !matches!(
        &element.draw,
        Draw::Effect { shader, .. } if shader.name == crate::gpu::programs::box_shadow::SHADER.name
    ) {
        return None;
    }
    let mut direct = element.clone();
    if let Some(resize) = composite.moved.0 {
        direct.geometry = resize.physical(direct.geometry);
        direct.clip = direct.clip.map(|clip| resize.physical(clip));
        direct.hole = direct.hole.and_then(|hole| {
            crate::scene::opaque_within(resize.exact(hole.to_f64()), (1.0, 1.0))
                .and_then(|inset| inset.intersection(direct.geometry))
        });
    }
    if composite.moved.0.is_none() && composite.moved.1.is_none() {
        direct.clip_to(composite.bounds);
    }
    direct.alpha *= composite.opacity;
    if composite.opacity < 1.0 {
        direct.opaque.clear();
    }
    if let Some(turn) = composite.moved.1 {
        direct.compose_rotation(turn.rotation());
    }
    Some(direct)
}
