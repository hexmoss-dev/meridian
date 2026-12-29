//! The banners notifications come as, at the top right of the display, the
//! newest on top: past three the oldest give way, but for one being
//! answered. Each slides in from the edge, stays its while unless the
//! pointer is on it, and slides back out; dragged aside it is thrown out,
//! and stays listed. None show while the Control Center lists them.

use std::{rc::Rc, time::Duration};

use meridian_config::groups;
use meridian_toolkit::{
    Context, DragPhase, Insets, Sender, Spring, Timer, Widget, WidgetInput, WidgetLayout,
    WidgetLook, WidgetMotion, column,
    surface::{
        Anchor, Component, KeyboardInteractivity, Layer, LayerOptions, Running, Surface, layer,
    },
};

use crate::{
    Shell, apps, config,
    notice::{self, Shown},
    notifications::{Banner, Notice, Notifications, Stay},
};

const STAYS_MSEC: u32 = 5000;
const MOST: usize = 3;
const WIDTH: f32 = 360.0;
const SPACING: f32 = 8.0;
const ROOM: Insets = Insets {
    top: 36.0,
    right: 28.0,
    bottom: 36.0,
    left: 168.0,
};
const EDGE: f32 = 32.0;
const SLIDE: Spring = Spring::SWIFT;

pub struct Banners {
    _app: Running<Showing>,
    _motion: config::Following,
}

impl Banners {
    pub fn install(shell: &Rc<Shell>) -> Self {
        let app = Running::new(&shell.display, |sender| Showing {
            sender,
            shell: Rc::clone(shell),
            shown: Vec::new(),
            hidden: false,
            surface_drawn: false,
            dragged: None,
        });
        let sender = app.sender();
        shell
            .notifications
            .follow_banners(move |banner| sender.send(Message::Banner(banner)));
        let sender = app.sender();
        let motion = config::follow::<groups::Motion>(move |_| {
            sender.send(Message::MotionChanged);
        });
        Self {
            _app: app,
            _motion: motion,
        }
    }
}

#[derive(Clone)]
pub enum Message {
    Banner(Banner),
    Row(notice::Event),
    /// The banner of a notification stayed its while.
    Stayed(u32),
    /// One slid out.
    Gone(u32),
    Shown,
    MotionChanged,
    Pointed(u32, bool),
    Touched(u32),
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Dwell {
    hovered: bool,
    dragging: bool,
    answering: bool,
    going: bool,
}

impl Dwell {
    fn paused(self) -> bool {
        self.hovered || self.dragging || self.answering || self.going
    }
}

struct Showing {
    sender: Sender<Message>,
    shell: Rc<Shell>,
    shown: Vec<Card>,
    hidden: bool,
    surface_drawn: bool,
    dragged: Option<(u32, f32)>,
}

struct Card {
    notice: Notice,
    stays: Option<Duration>,
    staying: Option<Timer>,
    dwell: Dwell,
    going: Option<(f32, f32, usize)>,
    skip_arrival: bool,
    copied: bool,
    answer: Option<String>,
}

impl Showing {
    fn notifications(&self) -> &Rc<Notifications> {
        &self.shell.notifications
    }

    fn find(&mut self, id: u32) -> Option<&mut Card> {
        self.shown.iter_mut().find(|shown| shown.notice.id == id)
    }

    fn came(&mut self, id: u32) {
        let Some(notice) = self.notifications().notice(id) else {
            return;
        };
        let stays = banner_dwell(notice.stays);
        let staying = stays.map(|stays| self.sender.after(stays, Message::Stayed(id)));
        if let Some(shown) = self.find(id) {
            shown.notice = notice;
            shown.stays = stays;
            shown.dwell.going = false;
            shown.staying = (!shown.dwell.paused()).then_some(staying).flatten();
            shown.going = None;
        } else {
            self.shown.insert(
                0,
                Card {
                    notice,
                    stays,
                    staying,
                    dwell: Dwell::default(),
                    going: None,
                    skip_arrival: false,
                    copied: false,
                    answer: None,
                },
            );
        }
        let staying: Vec<u32> = self
            .shown
            .iter()
            .filter(|shown| shown.going.is_none())
            .map(|shown| shown.notice.id)
            .collect();
        for oldest in staying.iter().skip(MOST).rev() {
            if self
                .find(*oldest)
                .is_some_and(|shown| shown.answer.is_none())
            {
                self.slide_out(*oldest, 1.0, 0.0);
            }
        }
    }

    fn slide_out(&mut self, id: u32, toward: f32, vx: f32) {
        if self.dragged.is_some_and(|(dragged, _)| dragged == id) {
            self.dragged = None;
        }
        if self.hidden || !self.surface_drawn {
            self.shown.retain(|shown| shown.notice.id != id);
            return;
        }
        let slot = self
            .shown
            .iter()
            .filter(|shown| shown.going.is_none())
            .position(|shown| shown.notice.id == id)
            .unwrap_or(0);
        if let Some(shown) = self.find(id) {
            shown.dwell.going = true;
            shown.dwell.dragging = false;
            shown.staying = None;
            shown.going = Some((toward, vx, slot));
        }
    }

    fn row_heard(&mut self, heard: notice::Event) {
        let notifications = Rc::clone(self.notifications());
        match heard {
            notice::Event::Dismiss(id) => notifications.dismiss(id),
            notice::Event::Activate(id, action) => notice::activate(&self.shell, id, &action),
            notice::Event::OpenLink(id, link) => {
                apps::open_uri(&link);
                self.slide_out(id, 1.0, 0.0);
            }
            notice::Event::Copy(id, code) => {
                self.shell.wayland.copy(&code);
                if let Some(shown) = self.find(id) {
                    shown.copied = true;
                }
                self.reset_dwell(id);
            }
            notice::Event::Dragged(id, drag) => match drag.phase {
                DragPhase::Began | DragPhase::Moved => {
                    self.dragged = Some((id, drag.dx));
                    self.set_dragging(id, true);
                }
                DragPhase::Ended | DragPhase::Refused => {
                    self.dragged = None;
                    self.set_dragging(id, false);
                    if drag.phase == DragPhase::Ended && notice::thrown(drag.dx, drag.vx, WIDTH) {
                        notifications.calm(id);
                        notifications.expire(id);
                        let toward = if drag.dx == 0.0 {
                            drag.vx.signum()
                        } else {
                            drag.dx.signum()
                        };
                        if drag.dx.abs() >= WIDTH + EDGE {
                            self.shown.retain(|shown| shown.notice.id != id);
                        } else {
                            self.slide_out(id, toward, drag.vx);
                        }
                    } else {
                        self.reset_dwell(id);
                    }
                }
            },
            notice::Event::Reply(id) => {
                if let Some(shown) = self.find(id) {
                    shown.answer = Some(String::new());
                    shown.dwell.answering = true;
                    shown.staying = None;
                }
            }
            notice::Event::Answered(id, answer) => {
                if let Some(shown) = self.find(id) {
                    shown.answer = Some(answer);
                }
            }
            notice::Event::Send(id) => {
                let answer = self
                    .find(id)
                    .and_then(|shown| shown.answer.clone())
                    .unwrap_or_default();
                notifications.reply(id, &answer);
            }
        }
    }

    fn pointed(&mut self, id: u32, on: bool) {
        if let Some(shown) = self.find(id) {
            shown.dwell.hovered = on;
        }
        self.reset_dwell(id);
    }

    fn set_dragging(&mut self, id: u32, dragging: bool) {
        if let Some(shown) = self.find(id) {
            shown.dwell.dragging = dragging;
            if dragging {
                shown.staying = None;
            }
        }
    }

    fn reset_dwell(&mut self, id: u32) {
        let sender = self.sender.clone();
        let Some(shown) = self.find(id) else {
            return;
        };
        shown.staying = if shown.dwell.paused() {
            None
        } else {
            shown
                .stays
                .map(|stays| sender.after(stays, Message::Stayed(id)))
        };
    }
}

impl Component for Showing {
    type Message = Message;

    fn update(&mut self, message: Message) {
        let _ = self.update_changed(message);
    }

    fn update_changed(&mut self, message: Message) -> bool {
        match message {
            Message::Banner(Banner::Came(id)) => self.came(id),
            Message::Banner(Banner::Updated(id)) => {
                let Some(notice) = self.notifications().notice(id) else {
                    return false;
                };
                let Some(shown) = self.find(id) else {
                    return false;
                };
                shown.notice = notice;
            }
            Message::Banner(Banner::Went(id)) => {
                if self.find(id).is_none() {
                    return false;
                }
                self.slide_out(id, 1.0, 0.0);
            }
            Message::Banner(Banner::Hidden(hidden)) => {
                if self.hidden == hidden {
                    return false;
                }
                self.hidden = hidden;
                if hidden {
                    self.surface_drawn = false;
                    self.shown.retain(|shown| shown.going.is_none());
                    for shown in &mut self.shown {
                        shown.skip_arrival = true;
                    }
                }
            }
            Message::Row(heard) => self.row_heard(heard),
            Message::Stayed(id) => {
                self.notifications().expire(id);
                self.slide_out(id, 1.0, 0.0);
            }
            Message::Gone(id) => {
                let before = self.shown.len();
                self.shown.retain(|shown| shown.notice.id != id);
                if self.shown.is_empty() {
                    self.surface_drawn = false;
                }
                return self.shown.len() != before;
            }
            Message::Shown => {
                self.surface_drawn = true;
                return false;
            }
            Message::MotionChanged => {}
            Message::Pointed(id, on) => {
                self.pointed(id, on);
                return false;
            }
            Message::Touched(id) => {
                self.reset_dwell(id);
                return false;
            }
        }
        true
    }

    fn view(&self, cx: &Context) -> Vec<Surface<Message>> {
        if self.hidden || self.shown.is_empty() {
            return Vec::new();
        }
        let motion_style = cx.style().motion_style;
        let spatial = crate::motion::spatial_enabled();
        let heard: Rc<dyn Fn(notice::Event) -> Message> = Rc::new(Message::Row);
        let mut stack_index = 0usize;
        let mut above = 0.0;
        let banners = self.shown.iter().map(|shown| {
            let (slot, gap) = if let Some((_, _, leaving_slot)) = shown.going {
                (leaving_slot, 0.0)
            } else {
                let current = stack_index;
                let current_gap = above;
                stack_index += 1;
                above = SPACING;
                (current, current_gap)
            };
            let dragged = self
                .dragged
                .filter(|(dragged, _)| *dragged == shown.notice.id)
                .map(|(_, dx)| dx);
            render_banner_item(shown, dragged, slot, gap, motion_style, spatial, &heard)
        });
        // The keyboard only while one can be answered, for its field.
        let keyboard = if self.shown.iter().any(|shown| shown.notice.reply.is_some()) {
            KeyboardInteractivity::OnDemand
        } else {
            KeyboardInteractivity::None
        };
        vec![
            layer(
                "banners",
                LayerOptions::new()
                    .layer(Layer::Top)
                    .anchor(Anchor::Top | Anchor::Right)
                    .keyboard(keyboard)
                    .namespace("notifications")
                    // The room round the banners, for their shadows, is the
                    // windows' under it.
                    .passive(true),
                column(banners).spacing(0.0).margin(ROOM),
            )
            .on_shown(Message::Shown)
            .fading(Spring::QUICK),
        ]
    }
}

fn render_banner_item(
    shown: &Card,
    dragged: Option<f32>,
    stack_index: usize,
    above: f32,
    motion_style: meridian_motion::MotionStyle,
    spatial: bool,
    heard: &Rc<dyn Fn(notice::Event) -> Message>,
) -> meridian_toolkit::View<Message> {
    let id = shown.notice.id;
    let drawn = Shown {
        copied: shown.copied,
        dragged,
        going: shown.going.map(|(toward, _, _)| toward),
        going_velocity: shown.going.map(|(_, vx, _)| vx),
        banner: true,
        answer: shown.answer.as_deref(),
        ..Shown::default()
    };
    let mut view = banner_card_view(&shown.notice, drawn, heard).margin(Insets {
        top: above,
        ..Insets::default()
    });
    let stack_scale = crate::motion::banner_stack_scale(motion_style, stack_index, spatial);
    if (stack_scale - 1.0).abs() > 1e-4 {
        view = view.scale(stack_scale);
    }
    if let Some((toward, _, _)) = shown.going {
        if let Some(spring) = banner_spring(dragged) {
            view = view.animate(spring);
        }
        let ((exit_x, exit_y), exit_turn) =
            crate::motion::banner_exit_pose(motion_style, toward, WIDTH, spatial);
        view = view
            .offset(exit_x, exit_y)
            .visible_height(0.0)
            .on_settled(Message::Gone(id));
        if exit_turn.abs() > 1e-4 {
            view = view.turn(exit_turn);
        }
        return view;
    }
    if let Some(spring) = banner_spring(dragged) {
        if shown.skip_arrival {
            view = view.animate(spring);
        } else {
            let pose = crate::motion::banner_enter_pose(motion_style, WIDTH);
            view = crate::motion::apply_arrival_pose(view, pose, spring, id);
        }
    }
    view
}

fn banner_card_view(
    notice: &Notice,
    drawn: Shown<'_>,
    heard: &Rc<dyn Fn(notice::Event) -> Message>,
) -> meridian_toolkit::View<Message> {
    let id = notice.id;
    notice::view(notice, drawn, WIDTH, heard)
        .min_size(WIDTH, 0.0)
        .max_width(WIDTH)
        .on_hover(move |on| Message::Pointed(id, on))
        .on_press_within(move |_, _| Message::Touched(id))
        .input_region()
        .key(id)
}

fn banner_dwell(stay: Stay) -> Option<Duration> {
    match stay {
        Stay::Usual => Some(Duration::from_millis(u64::from(STAYS_MSEC))),
        Stay::For(stays) => Some(stays),
        Stay::UntilDismissed => None,
    }
}

fn banner_spring(dragged: Option<f32>) -> Option<Spring> {
    dragged.is_none().then_some(SLIDE)
}

#[cfg(test)]
mod tests;
