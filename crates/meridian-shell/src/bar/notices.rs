//! The notifications listed in Notification Center, by app, the app with
//! the newest first: the newest of each, and the rest of an app's under it
//! once asked for, or an empty placeholder when none remain. A click on one
//! does what it offers and closes the card; dragged aside far enough, or
//! dismissed, it slides out as its room closes, and Clear All slides them
//! all out one after another. Rows come and go folding, so that none is
//! drawn over another as the list makes room or closes up.

use meridian_locale::tr;
use std::{
    collections::{HashMap, HashSet},
    hash::Hash,
    rc::Rc,
    time::Duration,
};

use meridian_toolkit::{
    Align, Axis, DragPhase, Font, Insets, Spring, Timer, View, Widget, WidgetLayout, WidgetLook,
    WidgetMotion, column, label, overlay, row, scroll,
};

use crate::{
    apps,
    bar::{Bars, Message},
    motion,
    notice::{self, PILL, Shown, pill},
};

const ROW_SPACING: f32 = 7.0;
const EMPTY_OPACITY: f32 = 0.7;
const EMPTY_ENDS: f32 = 36.0;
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
    initial_stagger: HashMap<u32, usize>,
    copied: Option<u32>,
    clearing: Vec<Timer>,
    clearing_ids: Vec<u32>,
}

impl Notices {
    fn clear_expanded(&mut self) {
        self.expanded.clear();
    }

    fn capture_initial_stagger(&mut self, groups: &[(String, Rc<[crate::notifications::Notice]>)]) {
        self.initial_stagger.clear();
        for (index, notice) in groups
            .iter()
            .filter_map(|(_, group)| group.first())
            .take(STAGGER_ROWS)
            .enumerate()
        {
            self.initial_stagger.insert(notice.id, index);
        }
    }

    fn prune_expanded<U, G: AsRef<[U]>>(&mut self, groups: &[(String, G)]) {
        self.expanded.retain(|app| {
            groups
                .iter()
                .any(|(name, group)| name == app && group.as_ref().len() > 1)
        });
    }
}

fn heard(heard: NoticesEvent) -> Message {
    Message::Notices(heard)
}

impl Bars {
    pub(super) fn notices_opened(&mut self) {
        let groups = self.shell.notifications.notices();
        self.notices.capture_initial_stagger(&groups);
    }

    pub(super) fn notices_closed(&mut self) {
        self.notices.initial_stagger.clear();
        if !self.notices.clearing_ids.is_empty() {
            let ids = std::mem::take(&mut self.notices.clearing_ids);
            self.notices.going.clear();
            self.notices.clearing.clear();
            self.notices.clear_expanded();
            self.shell.notifications.clear_ids(&ids);
        }
    }

    pub(super) fn notices_heard(&mut self, event: NoticesEvent) {
        let notifications = Rc::clone(&self.shell.notifications);
        match event {
            NoticesEvent::Row(row) => self.row_heard(row),
            NoticesEvent::Gone(id) => {
                self.notices.going.remove(&id);
                self.notices.initial_stagger.remove(&id);
                notifications.dismiss(id);
                let remaining = notifications.notices();
                self.notices.prune_expanded(&remaining);
            }
            NoticesEvent::Clear => self.clear_all(),
            NoticesEvent::Aside(id) => {
                self.notices.going.insert(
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
                let notices = &mut self.notices;
                notices.going.clear();
                notices.clearing.clear();
                let ids = std::mem::take(&mut notices.clearing_ids);
                notifications.clear_ids(&ids);
                let remaining = notifications.notices();
                notices.prune_expanded(&remaining);
            }
            NoticesEvent::More(app) => {
                let expanded = &mut self.notices.expanded;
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
                self.notices.copied = Some(id);
            }
            // Answered in place only on a banner.
            notice::Event::Reply(_) | notice::Event::Answered(..) | notice::Event::Send(_) => {}
            notice::Event::Dragged(id, drag) => {
                let moved = drag.dx;
                match drag.phase {
                    DragPhase::Began | DragPhase::Moved => {
                        self.notices.dragged = Some((id, moved));
                    }
                    DragPhase::Ended | DragPhase::Refused => {
                        self.notices.dragged = None;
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
            .notices
            .dragged
            .is_some_and(|(dragged, _)| dragged == id)
        {
            self.notices.dragged = None;
        }
        let wait = motion::settles(GLIDE);
        if wait.is_zero() {
            self.notices.going.remove(&id);
            self.shell.notifications.dismiss(id);
            let remaining = self.shell.notifications.notices();
            self.notices.prune_expanded(&remaining);
            return;
        }
        let gone = self.sender.after(wait, heard(NoticesEvent::Gone(id)));
        self.notices
            .going
            .insert(id, (Going { toward, velocity }, Some(gone)));
    }

    fn clear_all(&mut self) {
        if !self.notices.clearing.is_empty() {
            return;
        }
        let groups = self.shell.notifications.notices();
        let expanded = &self.notices.expanded;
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
        let staggered = &shown[..shown.len().min(STAGGER_ROWS)];
        let settings = crate::config::get();
        match clear_schedule(&settings, staggered.len()) {
            ClearSchedule::Immediate => {
                self.notices.going.clear();
                self.notices.clearing.clear();
                self.notices.clearing_ids.clear();
                self.notices.clear_expanded();
                self.shell.notifications.clear_ids(&all_ids);
            }
            ClearSchedule::Together(finish) => {
                for &id in staggered {
                    self.notices.going.insert(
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
                self.notices.clearing =
                    vec![self.sender.after(finish, heard(NoticesEvent::Cleared))];
                self.notices.clearing_ids = all_ids;
            }
            ClearSchedule::Staggered { apart, finish } => {
                let mut clearing: Vec<Timer> = (0u32..)
                    .zip(staggered)
                    .map(|(at, &id)| {
                        self.sender
                            .after(apart * at, heard(NoticesEvent::Aside(id)))
                    })
                    .collect();
                clearing.push(self.sender.after(finish, heard(NoticesEvent::Cleared)));
                self.notices.clearing = clearing;
                self.notices.clearing_ids = all_ids;
            }
        }
    }

    pub(super) fn notification_center_content(
        &self,
        motion_style: meridian_motion::MotionStyle,
    ) -> View<Message> {
        let groups = self.shell.notifications.notices();
        render_notification_center(
            &groups,
            &self.notices,
            self.card_inside(),
            motion_style,
            self.open_seq,
        )
    }
}

const STAGGER_ROWS: usize = 6;

fn render_notification_center(
    groups: &[(String, Rc<[crate::notifications::Notice]>)],
    notices: &Notices,
    width: f32,
    motion_style: meridian_motion::MotionStyle,
    open_seq: u64,
) -> View<Message> {
    if groups.is_empty() {
        return empty_notices_view(width);
    }
    let rows = notice_rows(groups, notices, width, motion_style, open_seq);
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
    column![heading, list]
        .spacing(ROW_SPACING)
        .key("notices")
        .clip()
        .collapse_transition()
        .animate(GLIDE)
        .into()
}

fn notice_rows(
    groups: &[(String, Rc<[crate::notifications::Notice]>)],
    notices: &Notices,
    width: f32,
    motion_style: meridian_motion::MotionStyle,
    open_seq: u64,
) -> Vec<View<Message>> {
    let clearing = !notices.clearing.is_empty();
    let row_heard: Rc<dyn Fn(notice::Event) -> Message> =
        Rc::new(|row| heard(NoticesEvent::Row(row)));
    let mut rows = Vec::new();
    // Room above every one but the first that stays.
    let mut above = 0.0;
    for (app, group) in groups {
        let expanded = notices.expanded.contains(app);
        let shown = if expanded { group.len() } else { 1 };
        for notice in &group[..shown] {
            let going = notices.going.get(&notice.id).map(|(going, _)| *going);
            let stagger = going
                .is_none()
                .then(|| notices.initial_stagger.get(&notice.id).copied())
                .flatten();
            let row = notice_row(
                notice,
                notices,
                width,
                going,
                stagger.map(|index| (motion_style, index, open_seq)),
                &row_heard,
            );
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
    rows
}

fn notice_row(
    notice: &crate::notifications::Notice,
    notices: &Notices,
    width: f32,
    going: Option<Going>,
    stagger: Option<(meridian_motion::MotionStyle, usize, u64)>,
    row_heard: &Rc<dyn Fn(notice::Event) -> Message>,
) -> View<Message> {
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
    let mut row = notice::view(notice, shown, width, row_heard);
    let Some(spring) = row_spring(dragged) else {
        return row;
    };
    row = row.animate(spring);
    if let Some((motion_style, index, open_seq)) = stagger {
        let enter_y = motion::notice_row_enter_y(motion_style, index);
        row = row
            .enter_from(0.0, enter_y, open_seq)
            .enter_opacity(0.0, open_seq);
    }
    row
}

fn empty_notices_view(width: f32) -> View<Message> {
    overlay![
        label(tr!("no-notifications"))
            .opacity(EMPTY_OPACITY)
            .align(Align::Center, Align::Center)
            .margin(Insets {
                top: EMPTY_ENDS,
                bottom: EMPTY_ENDS,
                ..Insets::default()
            })
    ]
    .min_size(width, 0.0)
    .key("empty-notices")
    .into()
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
    let visible = shown_count.min(STAGGER_ROWS);
    let apart = Duration::from_millis(motion::at_speed_for(settings, CLEARING_MSEC).into());
    let last = apart * u32::try_from(visible.saturating_sub(1)).unwrap_or(u32::MAX);
    ClearSchedule::Staggered {
        apart,
        finish: last + settle,
    }
}

#[cfg(test)]
mod tests;
