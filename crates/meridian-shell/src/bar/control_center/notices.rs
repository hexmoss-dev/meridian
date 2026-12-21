//! The notifications listed at the bottom of the card, by app, the app
//! with the newest first: the newest of each, and the rest of an app's
//! under it once asked for. A click on one does what it offers and closes
//! the card; dragged aside far enough, or dismissed, it slides out as its
//! room closes, and Clear All slides them all out one after another. Rows
//! come and go folding, so that none is drawn over another as the list
//! makes room or closes up.

use meridian_locale::tr;
use std::{
    collections::{HashMap, HashSet},
    hash::Hash,
    rc::Rc,
    time::Duration,
};

use meridian_toolkit::{
    Align, Axis, DragPhase, Font, Insets, Spring, Timer, View, Widget, WidgetLayout, WidgetLook,
    WidgetMotion, column, label, overlay, row, scroll, style::Style,
};

use super::Event;
use crate::{
    apps,
    bar::{Bars, Message},
    motion,
    notice::{self, PILL, Shown, pill},
};

const ROW_SPACING: f32 = 7.0;
const HEADING_ABOVE: f32 = 7.0;
const GLIDE: Spring = Spring::SWIFT;
/// How long after the one above it each row starts sliding out for Clear
/// All, at the usual pace.
const CLEARING_MSEC: u32 = 40;

#[derive(Clone)]
pub(in crate::bar) enum NoticesEvent {
    Row(notice::Event),
    Gone(u32),
    Clear,
    Aside(u32),
    Cleared,
    More(String),
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Going {
    toward: f32,
    velocity: f32,
}

#[derive(Default)]
pub(super) struct Notices {
    expanded: HashSet<String>,
    dragged: Option<(u32, f32)>,
    going: HashMap<u32, (Going, Option<Timer>)>,
    copied: Option<u32>,
    clearing: Vec<Timer>,
    clearing_ids: Vec<u32>,
}

fn heard(heard: NoticesEvent) -> Message {
    Message::Center(Event::Notices(heard))
}

impl Bars {
    pub(super) fn notices_heard(&mut self, event: NoticesEvent) {
        let notifications = Rc::clone(&self.shell.notifications);
        match event {
            NoticesEvent::Row(row) => self.row_heard(row),
            NoticesEvent::Gone(id) => {
                self.center.notices.going.remove(&id);
                notifications.dismiss(id);
            }
            NoticesEvent::Clear => self.clear_all(),
            NoticesEvent::Aside(id) => {
                self.center.notices.going.insert(
                    id,
                    (
                        Going {
                            toward: 1.0,
                            velocity: 0.0,
                        },
                        None,
                    ),
                );
            }
            NoticesEvent::Cleared => {
                let notices = &mut self.center.notices;
                notices.going.clear();
                notices.clearing.clear();
                let ids = std::mem::take(&mut notices.clearing_ids);
                notifications.clear_ids(&ids);
            }
            NoticesEvent::More(app) => {
                let expanded = &mut self.center.notices.expanded;
                if !expanded.remove(&app) {
                    expanded.insert(app);
                }
            }
        }
    }

    fn row_heard(&mut self, heard: notice::Event) {
        match heard {
            notice::Event::Dismiss(id) => self.slide_aside(id, 1.0, 0.0),
            notice::Event::Activate(id, action) => {
                notice::activate(&self.shell, id, &action);
                self.menu_closed();
            }
            notice::Event::OpenLink(_, link) => {
                apps::open_uri(&link);
                self.menu_closed();
            }
            notice::Event::Copy(id, code) => {
                self.shell.wayland.copy(&code);
                self.center.notices.copied = Some(id);
            }
            // Answered in place only on a banner.
            notice::Event::Reply(_) | notice::Event::Answered(..) | notice::Event::Send(_) => {}
            notice::Event::Dragged(id, drag) => {
                let moved = drag.dx;
                match drag.phase {
                    DragPhase::Began | DragPhase::Moved => {
                        self.center.notices.dragged = Some((id, moved));
                    }
                    DragPhase::Ended | DragPhase::Refused => {
                        self.center.notices.dragged = None;
                        if drag.phase == DragPhase::Ended
                            && notice::thrown(moved, drag.vx, self.card_inside())
                        {
                            let toward = if moved == 0.0 {
                                drag.vx.signum()
                            } else {
                                moved.signum()
                            };
                            self.slide_aside(id, toward, drag.vx);
                        }
                    }
                }
            }
        }
    }

    fn slide_aside(&mut self, id: u32, toward: f32, velocity: f32) {
        if self
            .center
            .notices
            .dragged
            .is_some_and(|(dragged, _)| dragged == id)
        {
            self.center.notices.dragged = None;
        }
        let wait = motion::settles(GLIDE);
        if wait.is_zero() {
            self.center.notices.going.remove(&id);
            self.shell.notifications.dismiss(id);
            return;
        }
        let gone = self.sender.after(wait, heard(NoticesEvent::Gone(id)));
        self.center
            .notices
            .going
            .insert(id, (Going { toward, velocity }, Some(gone)));
    }

    fn clear_all(&mut self) {
        if !self.center.notices.clearing.is_empty() {
            return;
        }
        let groups = self.shell.notifications.notices();
        let expanded = &self.center.notices.expanded;
        let all_ids: Vec<u32> = groups
            .iter()
            .flat_map(|(_, group)| group.iter().map(|notice| notice.id))
            .collect();
        let shown: Vec<u32> = groups
            .iter()
            .flat_map(|(app, group)| {
                let shown = if expanded.contains(app) {
                    group.len()
                } else {
                    1
                };
                group[..shown].iter().map(|notice| notice.id)
            })
            .collect();
        let settings = crate::config::get();
        match clear_schedule(&settings, shown.len()) {
            ClearSchedule::Immediate => {
                self.center.notices.going.clear();
                self.center.notices.clearing.clear();
                self.center.notices.clearing_ids.clear();
                self.shell.notifications.clear_ids(&all_ids);
            }
            ClearSchedule::Together(finish) => {
                for &id in &shown {
                    self.center.notices.going.insert(
                        id,
                        (
                            Going {
                                toward: 1.0,
                                velocity: 0.0,
                            },
                            None,
                        ),
                    );
                }
                self.center.notices.clearing =
                    vec![self.sender.after(finish, heard(NoticesEvent::Cleared))];
                self.center.notices.clearing_ids = all_ids;
            }
            ClearSchedule::Staggered { apart, finish } => {
                let mut clearing: Vec<Timer> = (0u32..)
                    .zip(&shown)
                    .map(|(at, &id)| {
                        self.sender
                            .after(apart * at, heard(NoticesEvent::Aside(id)))
                    })
                    .collect();
                clearing.push(self.sender.after(finish, heard(NoticesEvent::Cleared)));
                self.center.notices.clearing = clearing;
                self.center.notices.clearing_ids = all_ids;
            }
        }
    }

    pub(super) fn notices_view(&self, style: &Style) -> Option<View<Message>> {
        let groups = self.shell.notifications.notices();
        if groups.is_empty() {
            return None;
        }
        let notices = &self.center.notices;
        let clearing = !notices.clearing.is_empty();
        let width = self.card_inside();
        let row_heard: Rc<dyn Fn(notice::Event) -> Message> =
            Rc::new(|row| heard(NoticesEvent::Row(row)));
        let mut rows = Vec::new();
        // Room above every one but the first that stays.
        let mut above = 0.0;
        for (app, group) in groups.iter() {
            let expanded = notices.expanded.contains(app);
            let shown = if expanded { group.len() } else { 1 };
            for notice in &group[..shown] {
                let going = notices.going.get(&notice.id).map(|(going, _)| *going);
                let dragged = notices
                    .dragged
                    .filter(|(dragged, _)| *dragged == notice.id)
                    .map(|(_, dx)| dx);
                let shown = Shown {
                    copied: notices.copied == Some(notice.id),
                    dragged,
                    going: going.map(|going| going.toward),
                    going_velocity: going.map(|going| going.velocity),
                    sideways: true,
                    ..Shown::default()
                };
                let mut row = notice::view(style, notice, shown, width, &row_heard);
                if let Some(spring) = row_spring(dragged) {
                    row = row.animate(spring);
                }
                rows.push(element(row, notice.id, above, going.is_some()));
                if going.is_none() {
                    above = ROW_SPACING;
                }
            }
            if group.len() > 1 && !clearing {
                let text = if expanded {
                    tr!("show-less")
                } else {
                    let more = group.len() - 1;
                    tr!("count-more-from-app", count = more, app = app)
                };
                let more = pill(&text, PILL, heard(NoticesEvent::More(app.clone())))
                    .align(Align::Center, Align::Start)
                    .animate(GLIDE);
                rows.push(element(more, format!("more {app}"), above, false));
                above = ROW_SPACING;
            }
        }
        let heading = row![
            label(tr!("notifications"))
                .font(Font::HEADING)
                .expand_width()
                .align(Align::Start, Align::Center),
            pill(&tr!("clear-all"), PILL, heard(NoticesEvent::Clear)),
        ]
        .spacing(ROW_SPACING);
        // The list's own clip and scroll glide with the rows, for those
        // folding away not to be cut off at once.
        let list = overlay![
            scroll(Axis::Down, column(rows))
                .max_content_size(f32::INFINITY)
                .animate(GLIDE)
        ]
        .radius(notice::RADIUS)
        .clip()
        .animate(GLIDE);
        Some(
            column![heading, list]
                .spacing(ROW_SPACING)
                .margin(Insets {
                    top: HEADING_ABOVE,
                    ..Insets::default()
                })
                .key("notices")
                .clip()
                .collapse_transition()
                .animate(GLIDE)
                .into(),
        )
    }
}

fn element(content: View<Message>, key: impl Hash, above: f32, going: bool) -> View<Message> {
    let content = content.margin(Insets {
        top: if going { 0.0 } else { above },
        ..Insets::default()
    });
    let content = if going {
        content.visible_height(0.0)
    } else {
        content
    };
    overlay![content]
        .clip()
        .collapse_transition()
        .key(key)
        .animate(GLIDE)
        .into()
}

fn row_spring(dragged: Option<f32>) -> Option<Spring> {
    dragged.is_none().then_some(GLIDE)
}

#[derive(Debug, PartialEq, Eq)]
enum ClearSchedule {
    Immediate,
    Together(Duration),
    Staggered { apart: Duration, finish: Duration },
}

fn clear_schedule(settings: &meridian_config::groups::Motion, shown_count: usize) -> ClearSchedule {
    let settle = motion::settles_for(settings, GLIDE);
    if settle.is_zero() {
        return ClearSchedule::Immediate;
    }
    if !motion::spatial_enabled_for(settings) {
        return ClearSchedule::Together(settle);
    }
    let apart = Duration::from_millis(motion::at_speed_for(settings, CLEARING_MSEC).into());
    let last = apart * u32::try_from(shown_count.saturating_sub(1)).unwrap_or(u32::MAX);
    ClearSchedule::Staggered {
        apart,
        finish: last + settle,
    }
}

#[cfg(test)]
mod tests {
    use meridian_config::groups::Motion;

    use super::*;

    #[test]
    fn dragged_notice_row_tracks_without_glide_spring() {
        assert_eq!(row_spring(Some(18.0)), None);
        assert_eq!(row_spring(None), Some(GLIDE));
    }

    #[test]
    fn clear_schedule_skips_stagger_on_reduced_motion_and_clears_immediately_when_off() {
        let off = Motion {
            animations: false,
            ..Motion::default()
        };
        assert_eq!(clear_schedule(&off, 4), ClearSchedule::Immediate);

        let reduced = Motion {
            animations: true,
            reduced_motion: true,
            ..Motion::default()
        };
        let expected_settle = motion::settles_for(&reduced, GLIDE);
        assert_eq!(
            clear_schedule(&reduced, 4),
            ClearSchedule::Together(expected_settle)
        );
        assert!(expected_settle > motion::lingers_for(&reduced, GLIDE));

        let full = Motion::default();
        assert_eq!(
            clear_schedule(&full, 3),
            ClearSchedule::Staggered {
                apart: Duration::from_millis(u64::from(CLEARING_MSEC)),
                finish: Duration::from_millis(u64::from(CLEARING_MSEC) * 2)
                    + motion::settles_for(&full, GLIDE),
            }
        );
    }

    #[test]
    fn going_retains_throw_velocity() {
        let going = Going {
            toward: 1.0,
            velocity: 850.0,
        };
        assert_eq!(going.toward, 1.0);
        assert_eq!(going.velocity, 850.0);
    }
}
