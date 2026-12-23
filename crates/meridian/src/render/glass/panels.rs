use std::time::Instant;

use meridian_renderer::glass::{
    blur_unit,
    pane::{Contrast, Optics, Placed},
    reach, thinned,
};

use super::outward_sample;
use crate::{
    geometry::{Logical, Physical, Rectangle, Scale, Size},
    glass::{CardGlass, Glass},
    outputs::Output,
    render::Place,
    scene::Id,
};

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
    /// Minimum allocated backdrop size so panels that move and resize across
    /// items (such as the overview title pill) reuse one backdrop without
    /// expanding the per-frame blur region.
    pub min_backdrop: Option<Size<i32, Physical>>,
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
        min_backdrop: None,
    }
}

fn bar_panel<'a>(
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
        glass: card.bar(size.to_i32_round(), radius),
        size,
        room,
        min_backdrop: None,
    }
}

pub(super) fn title_pill_min_backdrop(
    height: i32,
    scale: Scale<f64>,
    optics: Optics,
) -> Size<i32, Physical> {
    let blur = thinned(3, optics.clarity, scale.x);
    let unit = blur_unit(blur.0, blur.1);
    let pill_width = crate::overview::TITLE_MAX_WIDTH * scale.x;
    let pill_height = f64::from(height) * scale.y;
    let shape = Placed {
        rect: Rectangle::from_size((pill_width, pill_height).into()),
        radii: [pill_height / 2.0; 4],
        opacity: 1.0,
        fade: 0.0,
        scale: scale.x,
        at_edge: [false; 4],
    };
    let [top, right, bottom, left] = outward_sample(&shape, optics.refraction as f32, optics.bend);
    let blur_reach = reach(blur.0, blur.1);
    Size::from((
        pill_width.ceil() as i32 + left + right + 2 * blur_reach + 2 * unit,
        pill_height.ceil() as i32 + top + bottom + 2 * blur_reach + 2 * unit,
    ))
}

fn overview_selected_panels<'a>(
    shell: &'a crate::state::Shell,
    overview: &'a crate::overview::Overview,
    (output_rect, place, now): (Rectangle<f64, Logical>, Place, Instant),
    card: &mut Option<CardGlass>,
    panels: &mut Vec<Panel<'a>>,
) {
    let look = &shell.desktop.look;
    let Some(id) = overview.title_window() else {
        return;
    };
    let Some(window) = shell.windows.iter().find(|window| window.id == id) else {
        return;
    };
    if shell.streams.of_surface(window.wl_surface()).is_some() {
        return;
    }
    let Some(pose) = overview.pose(id, now, window.pose(now)) else {
        return;
    };
    if !pose.frame.overlaps(output_rect) {
        return;
    }
    if let Some(title) = &overview.title {
        let mut panel = bar_panel(
            card,
            look,
            &overview.title_pill,
            title.size.to_f64(),
            (title.size.h + 1) / 2,
            None,
        );
        panel.min_backdrop = Some(title_pill_min_backdrop(
            title.size.h,
            place.scale,
            shell.desktop.shell_optics,
        ));
        panels.push(panel);
    }
}

fn overview_close_panel<'a>(
    shell: &'a crate::state::Shell,
    overview: &'a crate::overview::Overview,
    (output_rect, place, now): (Rectangle<f64, Logical>, Place, Instant),
    card: &mut Option<CardGlass>,
    panels: &mut Vec<Panel<'a>>,
) {
    let Some(id) = overview.closer() else {
        return;
    };
    let Some(window) = shell.windows.iter().find(|window| window.id == id) else {
        return;
    };
    let Some(pose) = overview.pose(id, now, window.pose(now)) else {
        return;
    };
    if !pose.frame.overlaps(output_rect) {
        return;
    }
    let hovered = overview.close_hovered();
    let pressed = overview.close_pressed();
    let area = crate::overview::close_button_area(pose.frame, hovered, pressed);
    let room = overview.open_still(now).then(|| {
        let room_frame = overview.resting_frame(id).unwrap_or(pose.frame);
        let room_rect = crate::overview::close_button_area(room_frame, true, false);
        place.physical_rect(room_rect).to_i32_up()
    });
    let mut panel = bar_panel(
        card,
        &shell.desktop.look,
        &overview.close_button,
        area.size,
        (area.size.h / 2.0).round() as i32,
        room,
    );
    if hovered || pressed {
        panel.glass.contrast = Contrast::Dark;
    }
    panels.push(panel);
}

fn overview_strip_panels<'a>(
    shell: &'a crate::state::Shell,
    overview: &'a crate::overview::Overview,
    output: &Output,
    card: &mut Option<CardGlass>,
    panels: &mut Vec<Panel<'a>>,
) {
    let look = &shell.desktop.look;
    for thumbnail in overview
        .strip
        .iter()
        .filter(|thumbnail| &thumbnail.output == output && thumbnail.texture.is_some())
    {
        let Some(stream) = shell.streams.of_workspace(thumbnail.workspace) else {
            continue;
        };
        if overview.stream_closer() == Some(thumbnail.workspace) {
            let close = crate::render::stream::close_button(thumbnail.frame);
            panels.push(bar_panel(
                card,
                look,
                &stream.ids.close,
                close.size,
                (close.size.h / 2.0).round() as i32,
                None,
            ));
        }
        if !shell.workspaces.is_active(thumbnail.workspace) {
            let chip = crate::render::stream::chip_rect(stream, thumbnail.frame, true);
            panels.push(bar_panel(
                card,
                look,
                &stream.ids.chip,
                chip.size,
                (chip.size.h / 2.0).round() as i32,
                None,
            ));
        }
    }
}

fn pill_panel<'a>(
    card: &mut Option<CardGlass>,
    look: &crate::settings::Look,
    id: &'a Id,
    rect: Rectangle<f64, Logical>,
    contrast: Option<Contrast>,
) -> Panel<'a> {
    let mut panel = bar_panel(
        card,
        look,
        id,
        rect.size,
        (rect.size.h / 2.0).round() as i32,
        None,
    );
    if let Some(contrast) = contrast {
        panel.glass.contrast = contrast;
    }
    panel
}

fn stream_window_panels<'a>(
    shell: &'a crate::state::Shell,
    output: &Output,
    (output_rect, now): (Rectangle<f64, Logical>, Instant),
    card: &mut Option<CardGlass>,
    panels: &mut Vec<Panel<'a>>,
) {
    let look = &shell.desktop.look;
    let overview = shell.overview.as_ref();
    for window in &shell.windows {
        let Some(stream) = shell.streams.of_surface(window.wl_surface()) else {
            continue;
        };
        let (frame, scale, active_overview) = if let Some(overview) = overview {
            if overview.progress(now) <= 0.0 {
                continue;
            }
            let Some(pose) = overview.pose(window.id, now, window.pose(now)) else {
                continue;
            };
            let w = f64::from(window.frame().size.w);
            (
                pose.frame,
                if w > 0.0 { pose.frame.size.w / w } else { 1.0 },
                true,
            )
        } else if shell
            .workspaces
            .window_offset(window, output, now)
            .is_some()
            && window.drawn()
        {
            (window.pose(now).frame, 1.0, false)
        } else {
            continue;
        };
        if !frame.overlaps(output_rect) {
            continue;
        }
        if active_overview && shell.workspaces.is_active(window.workspace) {
            let chip = crate::render::stream::chip_rect(stream, frame, false);
            panels.push(pill_panel(card, look, &stream.ids.chip, chip, None));
        }
        if let Some(lost) = &stream.lost {
            let places = lost.places(frame, scale);
            panels.push(pill_panel(
                card,
                look,
                &stream.ids.lost_close,
                places.close,
                Some(Contrast::Dark),
            ));
            panels.push(pill_panel(
                card,
                look,
                &stream.ids.connect,
                places.connect,
                Some(Contrast::Dark),
            ));
        }
    }
}

fn stream_glass_panels<'a>(
    shell: &'a crate::state::Shell,
    output: &Output,
    (output_rect, now): (Rectangle<f64, Logical>, Instant),
    card: &mut Option<CardGlass>,
    panels: &mut Vec<Panel<'a>>,
) {
    let look = &shell.desktop.look;
    if let Some(overview) = shell.overview.as_ref().filter(|o| o.progress(now) > 0.0)
        && let Some((workspace, card_rect, _)) = overview.asking(output, now)
        && let Some(stream) = shell.streams.of_workspace(workspace)
        && let Some(question) = &stream.question
    {
        let places = question.places(card_rect);
        panels.push(pill_panel(card, look, &stream.ids.keep, places.keep, None));
        panels.push(pill_panel(
            card,
            look,
            &stream.ids.end,
            places.end,
            Some(Contrast::Dark),
        ));
    }
    stream_window_panels(shell, output, (output_rect, now), card, panels);
}

fn overview_panels<'a>(
    shell: &'a crate::state::Shell,
    output: &Output,
    now: Instant,
    card: &mut Option<CardGlass>,
    panels: &mut Vec<Panel<'a>>,
) {
    let output_rect = crate::shell::output_area(output).to_f64();
    stream_glass_panels(shell, output, (output_rect, now), card, panels);
    let Some(overview) = shell.overview.as_ref().filter(|o| o.progress(now) > 0.0) else {
        return;
    };
    let place = Place::of(output);
    overview_selected_panels(shell, overview, (output_rect, place, now), card, panels);
    overview_close_panel(shell, overview, (output_rect, place, now), card, panels);
    overview_strip_panels(shell, overview, output, card, panels);
}

/// The panels Meridian draws on glass on `output`, while glass is on.
pub fn panels<'a>(shell: &'a crate::state::Shell, output: &Output, now: Instant) -> Vec<Panel<'a>> {
    if !shell.desktop.glass {
        return Vec::new();
    }
    let look = &shell.desktop.look;
    let corner_scale = shell.corner_scale(now);
    let rounded = |radius: f64| (radius * f64::from(corner_scale)).round() as i32;
    let mut card = None;
    let mut panels = Vec::new();
    for switcher in [&shell.switcher, &shell.switcher_leaving]
        .into_iter()
        .flatten()
        .filter(|switcher| &switcher.output == output)
    {
        panels.push(Panel {
            id: &switcher.card.fill,
            glass: switcher.glass(look, corner_scale),
            size: switcher.panel.size,
            room: None,
            min_backdrop: None,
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
    if shell
        .workspaces
        .scratchpad_shown(&output.name(), now)
        .is_some()
    {
        let size = crate::shell::output_area(output).size;
        let card = *card.get_or_insert_with(|| CardGlass::for_look(look));
        let mut glass = card.across(size);
        glass.contrast = Contrast::Adaptive;
        panels.push(Panel {
            id: &shell.scratchpad.pane,
            glass,
            size: size.to_f64(),
            room: None,
            min_backdrop: None,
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
        let mut panel = card_panel(
            &mut card,
            look,
            &snapping.id,
            size,
            rounded(f64::from(crate::window::CORNER_RADIUS)),
            Some(place.physical_rect(snapping.room()).to_i32_up()),
        );
        panel.glass.contrast = Contrast::Adaptive;
        panels.push(panel);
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
    overview_panels(shell, output, now, &mut card, &mut panels);
    panels
}
