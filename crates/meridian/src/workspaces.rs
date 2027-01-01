//! Workspaces: sets of windows, each display with a row of its own, one of
//! them shown at a time, slid between from left to right. A window is on
//! the display its workspace is on, and the rows change apart: showing a
//! workspace on one display leaves the others as they are. Another
//! machine's display streamed here has a workspace of its own at the end of
//! a row, after the last of the others, which come and go before it.

mod list;
mod row;
mod scratchpad;

use std::time::Instant;

use crate::{
    animation::{Kind, Spring},
    layers::zones_leave,
    outputs::Output,
    seat::{events::InputTime, pointer::PointerGrab},
    settings::{WorkspaceCount, WorkspaceTarget},
    shell::output_area,
    state::State,
    window::{Window, WindowId, center},
};

use self::scratchpad::ScratchpadTransition;
pub use self::{
    list::WorkspaceList,
    row::{Going, Row, WorkspaceTravel},
    scratchpad::{ScratchpadPose, apply_scratchpad_pose},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WorkspaceId(u64);

/// The workspace in no row whose windows show, floating, over the one a
/// display shows while it is called up.
pub const SCRATCHPAD: WorkspaceId = WorkspaceId(u64::MAX);
/// Caps ordinary workspaces per display so a window rule or config value
/// cannot stall the main loop or exhaust memory.
pub const MAX_WORKSPACES: usize = 32;

#[derive(Debug)]
pub struct Workspaces {
    rows: Vec<Row>,
    next: u64,
    scratchpad: Option<String>,
    scratchpad_transition: Option<ScratchpadTransition>,
    /// The window a pointer or a finger moves, taken along to the workspace
    /// switched to: drawn in place while the row slides under it.
    pub carried: Option<WindowId>,
}

impl Default for Workspaces {
    /// One row, for the first display to come, so that windows have a
    /// workspace before there is one.
    fn default() -> Self {
        let first = WorkspaceId(0);
        Self {
            rows: vec![Row::single(String::new(), first)],
            next: 1,
            scratchpad: None,
            scratchpad_transition: None,
            carried: None,
        }
    }
}

impl Workspaces {
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// The row of the display named `output`.
    pub fn row(&self, output: &str) -> Option<&Row> {
        self.rows.iter().find(|row| row.output == output)
    }

    pub fn row_mut(&mut self, output: &str) -> Option<&mut Row> {
        self.rows.iter_mut().find(|row| row.output == output)
    }

    /// The row a workspace is in.
    pub fn row_of(&self, id: WorkspaceId) -> Option<&Row> {
        self.rows.iter().find(|row| row.order.contains(&id))
    }

    fn row_of_mut(&mut self, id: WorkspaceId) -> Option<&mut Row> {
        self.rows.iter_mut().find(|row| row.order.contains(&id))
    }

    /// The name of the display a workspace is on; the scratchpad's while
    /// it shows.
    pub fn output_of(&self, id: WorkspaceId) -> Option<&str> {
        if id == SCRATCHPAD {
            return self.scratchpad.as_deref();
        }
        self.row_of(id).map(|row| row.output.as_str())
    }

    /// Whether a workspace is the one its display shows, or the scratchpad
    /// called up.
    pub fn is_active(&self, id: WorkspaceId) -> bool {
        if id == SCRATCHPAD {
            return self.scratchpad.is_some();
        }
        self.row_of(id).is_some_and(|row| row.active == id)
    }

    /// The display the scratchpad shows over, while it is called up.
    pub fn scratchpad(&self) -> Option<&str> {
        self.scratchpad.as_deref()
    }

    pub(crate) fn call_scratchpad_up(&mut self, output: String, going: Option<Going>) {
        self.scratchpad = Some(output.clone());
        let previous = self.scratchpad_transition.take();
        self.scratchpad_transition =
            going.map(|going| ScratchpadTransition::enter(output, going, previous));
    }

    pub(crate) fn send_scratchpad_away(&mut self, going: Option<Going>) {
        let Some(output) = self.scratchpad.take() else {
            return;
        };
        let previous = self.scratchpad_transition.take();
        self.scratchpad_transition =
            going.map(|going| ScratchpadTransition::leave(output, going, previous));
    }

    /// Current scratchpad enter/exit transition pose while animating.
    pub fn scratchpad_pose(&self, now: Instant) -> Option<ScratchpadPose> {
        self.scratchpad_transition
            .as_ref()
            .map(|transition| transition.sample(now))
    }

    /// How much of the scratchpad's glass shows over `output` at `now`:
    /// all of it once settled up, fading in on enter and out on leave.
    pub fn scratchpad_shown(&self, output: &str, now: Instant) -> Option<f32> {
        if let Some(transition) = self
            .scratchpad_transition
            .as_ref()
            .filter(|transition| transition.output == output)
        {
            if !transition.entering && transition.crossed_hidden(now) {
                return None;
            }
            return Some(transition.progress_at(now).clamp(0.0, 1.0) as f32);
        }
        (self.scratchpad.as_deref() == Some(output)).then_some(1.0)
    }

    /// Whether a window is on a workspace: its own, or any ordinary one on
    /// its display when it is sticky.
    pub fn holds(&self, window: &Window, id: WorkspaceId) -> bool {
        window.workspace == id
            || (window.sticky
                && self
                    .row_of(id)
                    .is_some_and(|row| !row.is_stream(id) && row.order.contains(&window.workspace)))
    }

    /// Whether a window's workspace is shown, or it is sticky on an ordinary
    /// workspace.
    pub fn shows(&self, window: &Window) -> bool {
        if window.sticky {
            return self.row_of(window.workspace).map_or_else(
                || self.is_active(window.workspace),
                |row| !row.is_stream(row.active()),
            );
        }
        self.is_active(window.workspace)
    }

    /// Where a window is drawn across `output` at `now`: as its workspace
    /// is, or in place on every ordinary one when it is sticky. A workspace
    /// slides across its own display only.
    pub fn window_offset(&self, window: &Window, output: &Output, now: Instant) -> Option<f64> {
        self.window_travel(window, output, now)
            .map(|travel| travel.offset)
    }

    /// Horizontal offset and workspace travel kinematics for `window` on
    /// `output` at `now`.
    pub fn window_travel(
        &self,
        window: &Window,
        output: &Output,
        now: Instant,
    ) -> Option<WorkspaceTravel> {
        if self.carried == Some(window.id) {
            return Some(WorkspaceTravel {
                incoming: true,
                ..WorkspaceTravel::default()
            });
        }
        if window.workspace == SCRATCHPAD {
            let visible = self.scratchpad.is_some()
                || self
                    .scratchpad_transition
                    .as_ref()
                    .is_some_and(|t| t.entering || !t.crossed_hidden(now));
            return visible.then_some(WorkspaceTravel {
                incoming: true,
                ..WorkspaceTravel::default()
            });
        }
        let row = self.row_of(window.workspace)?;
        let width = f64::from(output_area(output).size.w);
        let travel = if window.sticky {
            row.sticky_travel_state(now, width)?
        } else {
            row.travel_state(window.workspace, now, width)?
        };
        (travel.offset == 0.0 || row.output == output.name()).then_some(travel)
    }

    /// How opaque a window is drawn at `now`, as its workspace fades in or
    /// out.
    pub fn window_opacity(&self, window: &Window, now: Instant) -> f32 {
        if self.carried == Some(window.id) {
            return 1.0;
        }
        if window.workspace == SCRATCHPAD {
            return self
                .scratchpad_transition
                .as_ref()
                .filter(|t| t.reduced)
                .map_or(1.0, |t| t.progress_at(now).clamp(0.0, 1.0) as f32);
        }
        self.row_of(window.workspace).map_or(1.0, |row| {
            if window.sticky {
                row.sticky_opacity(now)
            } else {
                row.opacity(window.workspace, now)
            }
        })
    }

    pub fn sliding(&self) -> bool {
        self.scratchpad_transition.is_some()
            || self
                .rows
                .iter()
                .any(|row| row.leaving.is_some() || row.travel.is_some())
    }

    /// Lets go of the slides that have played; whether one did.
    pub fn finish_slides(&mut self, now: Instant) -> bool {
        let mut finished = self
            .scratchpad_transition
            .take_if(|transition| transition.done(now))
            .is_some();
        for row in &mut self.rows {
            finished |= row.leaving.take_if(|(_, fade)| fade.done(now)).is_some();
            finished |= row
                .travel
                .take_if(|travel| {
                    travel.settle.is_some_and(|settle| settle.done(now))
                        && travel.lift.is_none_or(|lift| lift.done(now))
                })
                .is_some();
        }
        if !self.sliding() {
            self.carried = None;
        }
        finished
    }

    fn activate(&mut self, id: WorkspaceId, going: Option<Going>) {
        if let Some(row) = self.row_of_mut(id)
            && let Some(index) = row.index_of(id)
        {
            row.activate(index, going);
        }
    }

    /// Adds workspaces at the end of a display's row until there are
    /// `count`, capped at [`MAX_WORKSPACES`].
    pub fn grow_to(&mut self, output: &str, count: usize) {
        let count = count.min(MAX_WORKSPACES);
        let Self { rows, next, .. } = self;
        if let Some(row) = rows.iter_mut().find(|row| row.output == output) {
            while row.ordinary() < count {
                row.add(next);
            }
        }
    }

    /// Adds a workspace for a stream at the end of a display's row.
    pub fn add_stream(&mut self, output: &str) -> Option<WorkspaceId> {
        let Self { rows, next, .. } = self;
        let row = rows.iter_mut().find(|row| row.output == output)?;
        Some(row.add_stream(next))
    }

    /// Takes a stream's workspace away: the workspace its windows go to,
    /// shown instead if it was.
    pub fn remove_stream(&mut self, id: WorkspaceId) -> Option<WorkspaceId> {
        Some(self.row_of_mut(id)?.remove_stream(id))
    }

    pub fn is_stream(&self, id: WorkspaceId) -> bool {
        self.row_of(id).is_some_and(|row| row.is_stream(id))
    }

    /// Keeps every row as `count` has it, given which workspaces have
    /// windows; each taken away, with the workspace its windows go to.
    pub fn tidy(
        &mut self,
        count: WorkspaceCount,
        occupied: impl Fn(WorkspaceId) -> bool,
    ) -> Vec<(WorkspaceId, WorkspaceId)> {
        let Self { rows, next, .. } = self;
        rows.iter_mut()
            .flat_map(|row| row.tidy(next, count, &occupied))
            .collect()
    }

    fn attach(&mut self, output: &str, outputs: &[String]) {
        if self.row(output).is_some() {
            return;
        }
        if let Some(row) = self
            .rows
            .iter_mut()
            .find(|row| !outputs.contains(&row.output))
        {
            output.clone_into(&mut row.output);
            return;
        }
        let id = WorkspaceId(self.next);
        self.next += 1;
        self.rows.push(Row::single(output.to_owned(), id));
    }

    fn detach(&mut self, output: &str, into: Option<&str>) -> Vec<(WorkspaceId, WorkspaceId)> {
        if self.scratchpad.as_deref() == Some(output) {
            self.scratchpad = None;
        }
        if self
            .scratchpad_transition
            .as_ref()
            .is_some_and(|transition| transition.output == output)
        {
            self.scratchpad_transition = None;
        }
        let Some(into) = into.filter(|&into| into != output && self.row(into).is_some()) else {
            return Vec::new();
        };
        let Some(index) = self.rows.iter().position(|row| row.output == output) else {
            return Vec::new();
        };
        let gone = self.rows.remove(index);
        self.grow_to(into, gone.ordinary());
        let Some(row) = self.row_mut(into) else {
            return Vec::new();
        };
        // Streams go along, each its own workspace still.
        for &stream in &gone.streams {
            row.order.push(stream);
            row.streams.push(stream);
        }
        gone.order[..gone.ordinary()]
            .iter()
            .copied()
            .zip(row.order.iter().copied())
            .collect()
    }
}

impl State {
    pub(crate) fn current_output(&self) -> Option<Output> {
        self.output_at(self.shell.pointer)
            .or_else(|| self.panel_output())
    }

    pub(crate) fn current_row(&self) -> Option<&Row> {
        let output = self.current_output()?;
        self.shell.workspaces.row(&output.name())
    }

    pub(crate) fn current_workspace(&self) -> WorkspaceId {
        self.current_row()
            .or_else(|| self.shell.workspaces.rows().first())
            .map_or(WorkspaceId(0), Row::active)
    }

    pub(crate) fn ordinary_workspace(&self) -> WorkspaceId {
        self.current_row()
            .or_else(|| self.shell.workspaces.rows().first())
            .map_or(WorkspaceId(0), Row::ordinary_active)
    }

    pub(crate) fn row_of_window(&self, id: WindowId) -> Option<&Row> {
        let window = self.shell.window(id)?;
        self.shell.workspaces.row_of(window.workspace)
    }

    pub(crate) fn workspaces_attach(&mut self, output: &Output) {
        let outputs: Vec<String> = self.shell.outputs.iter().map(Output::name).collect();
        self.shell.workspaces.attach(&output.name(), &outputs);
        self.tidy_workspaces();
    }

    pub(crate) fn workspaces_detach(&mut self, output: &Output) {
        let scratchpad_was_here =
            self.shell.workspaces.scratchpad() == Some(output.name().as_str());
        let into = self.shell.outputs.first().map(Output::name);
        let merged = self
            .shell
            .workspaces
            .detach(&output.name(), into.as_deref());
        for window in &mut self.shell.windows {
            if let Some(&(_, into)) = merged.iter().find(|(gone, _)| *gone == window.workspace) {
                window.workspace = into;
            }
        }
        if scratchpad_was_here {
            self.shell.scratchpad.clear_before();
            if self
                .focused()
                .and_then(|id| self.shell.window(id))
                .is_some_and(|window| window.workspace == SCRATCHPAD)
            {
                self.focus_front();
            }
        }
        self.tidy_workspaces();
    }

    pub(crate) fn is_stream_window(&self, id: WindowId) -> bool {
        self.stream_of_window(id).is_some()
            || self
                .shell
                .window(id)
                .is_some_and(|window| self.shell.workspaces.is_stream(window.workspace))
    }

    pub(crate) fn after_active_workspace_changed(&mut self, changed_outputs: &[String]) {
        if changed_outputs.is_empty() {
            return;
        }
        let focus_needs_update = match self.focused() {
            None => true,
            Some(id) => self.shell.window(id).is_none_or(|window| {
                !self.shell.shows(window)
                    || self
                        .shell
                        .workspaces
                        .output_of(window.workspace)
                        .is_some_and(|output| changed_outputs.iter().any(|name| name == output))
            }),
        };
        if focus_needs_update {
            let target = self
                .current_output()
                .map(|output| output.name())
                .filter(|name| changed_outputs.contains(name))
                .and_then(|name| self.front_on(&name))
                .or_else(|| {
                    changed_outputs
                        .iter()
                        .find_map(|output| self.front_on(output))
                })
                .or_else(|| self.front());
            self.focus(target);
            if target.is_none() {
                self.focus_desktop_layer();
            }
        }
        self.repoint(InputTime::now());
        self.queue_frame();
        self.tty_refresh_policy();
    }

    pub(crate) fn tidy_workspaces(&mut self) {
        self.end_show_desktop_elsewhere();
        let active_before: Vec<(String, WorkspaceId)> = self
            .shell
            .workspaces
            .rows()
            .iter()
            .map(|row| (row.output.clone(), row.active()))
            .collect();
        let windows = &self.shell.windows;
        let occupied = |id: WorkspaceId| {
            windows.iter().any(|window| {
                window.mapped && !window.sticky && !window.minimized && window.workspace == id
            })
        };
        let removed = self
            .shell
            .workspaces
            .tidy(self.shell.desktop.workspaces, occupied);
        let mut removed_outputs = Vec::new();
        for (gone, into) in removed {
            if let Some(output) = self.shell.workspaces.output_of(into)
                && !removed_outputs.iter().any(|name| name == output)
            {
                removed_outputs.push(output.to_owned());
            }
            for window in &mut self.shell.windows {
                if window.workspace == gone {
                    window.workspace = into;
                }
            }
        }
        for output in &removed_outputs {
            self.clear_swipe_hold_on(output);
        }
        let active_changed: Vec<String> = self
            .shell
            .workspaces
            .rows()
            .iter()
            .filter(|row| {
                active_before
                    .iter()
                    .any(|(output, before)| output == &row.output && *before != row.active())
            })
            .map(|row| row.output.clone())
            .collect();
        self.overview_sync();
        self.tell_streams_shown();
        if !active_changed.is_empty() {
            self.after_active_workspace_changed(&active_changed);
        } else if !removed_outputs.is_empty() {
            self.queue_frame();
        }
    }

    /// Shows the workspace at `index` of the display the pointer is on,
    /// and gives the keyboard to the window used last there.
    pub fn switch_workspace(&mut self, index: usize) {
        if let Some(&id) = self.current_row().and_then(|row| row.ids().get(index)) {
            self.switch_workspace_to(id);
        }
    }

    #[cfg(test)]
    pub(crate) fn switch_workspace_at(&mut self, index: usize, now: Instant) {
        if let Some(&id) = self.current_row().and_then(|row| row.ids().get(index)) {
            if self.overview_active() && !self.shell.workspaces.is_active(id) {
                self.overview_workspace(id);
            } else {
                self.switch_to_workspace_at(id, now);
            }
        }
    }

    pub(crate) fn switch_workspace_to(&mut self, id: WorkspaceId) {
        if self.overview_active() && !self.shell.workspaces.is_active(id) {
            self.overview_workspace(id);
        } else {
            self.switch_to_workspace(id);
        }
    }

    pub(crate) fn switch_to_workspace(&mut self, id: WorkspaceId) {
        self.switch_to_workspace_at(id, Instant::now());
    }

    fn switch_to_workspace_at(&mut self, id: WorkspaceId, now: Instant) {
        self.show_workspace_at(id, now);
        let output = self.shell.workspaces.output_of(id).map(str::to_owned);
        let carried = self.shell.workspaces.carried.filter(|&carried| {
            self.shell
                .window(carried)
                .is_some_and(|window| window.workspace == id)
        });
        self.focus(carried.or_else(|| output.and_then(|output| self.front_on(&output))));
    }

    fn show_workspace(&mut self, id: WorkspaceId) {
        self.show_workspace_at(id, Instant::now());
    }

    fn show_workspace_at(&mut self, id: WorkspaceId, now: Instant) {
        let Some(row) = self.shell.workspaces.row_of(id) else {
            return;
        };
        if id == row.active() {
            return;
        }
        // An overview still closing would be laid out again around the
        // workspace coming, its cards sliding over the desktop's own slide.
        self.shell.overview.take_if(|overview| !overview.active);
        self.close_overview(None);
        let animations = self.shell.desktop.animations;
        let style = animations.effective_style();
        let spring = if animations.reduced {
            animations.spring_calm(Spring::SMOOTH)
        } else {
            let response = match style {
                crate::animation::MotionStyle::DepthPeel => 0.42,
                crate::animation::MotionStyle::MagneticFan => 0.40,
                crate::animation::MotionStyle::StackLift => 0.34,
            };
            Spring::new(response).at_speed(animations.pace())
        };
        let going = animations.enabled.then(|| Going {
            spring,
            style,
            speed: animations.pace(),
            reduced: animations.reduced,
            now,
        });
        self.activate_workspace(id, going);
    }

    pub(crate) fn activate_workspace(&mut self, id: WorkspaceId, going: Option<Going>) {
        self.shell.workspaces.carried = self.carry_held_window(id);
        let windows = &self.shell.windows;
        self.shell.closing.retain(|closing| {
            !closing.window.is_some_and(|win_id| {
                windows
                    .iter()
                    .find(|window| window.id == win_id)
                    .is_some_and(|window| window.workspace == id)
            })
        });
        self.shell.workspaces.activate(id, going);
        self.tidy_workspaces();
        self.repoint(InputTime::now());
    }

    fn carry_held_window(&mut self, to: WorkspaceId) -> Option<WindowId> {
        let held = self
            .seat
            .pointer
            .grab()
            .and_then(|grab| match grab {
                PointerGrab::Move(grab) => Some(grab.window),
                _ => None,
            })
            .or_else(|| self.seat.touch.moved_window())?;
        let window = self.shell.window(held)?;
        if window.sticky
            || window.workspace == SCRATCHPAD
            || window.workspace == to
            || self.shell.workspaces.is_stream(to)
            || self.shell.workspaces.is_stream(window.workspace)
        {
            return None;
        }
        self.row_of_window(held)?.index_of(to)?;
        self.send_to_workspace_inner(held, to, false);
        Some(held)
    }

    pub(crate) fn show_workspace_of(&mut self, id: WindowId) {
        let workspace = self.shell.window(id).and_then(|window| {
            if window.sticky {
                self.shell
                    .workspaces
                    .row_of(window.workspace)
                    .filter(|row| row.is_stream(row.active()))
                    .map(Row::ordinary_active)
            } else {
                Some(window.workspace)
            }
        });
        match workspace {
            Some(SCRATCHPAD) if self.shell.workspaces.scratchpad.is_none() => {
                if let Some(output) = self.current_output() {
                    self.show_scratchpad(&output);
                }
            }
            Some(workspace) => self.show_workspace(workspace),
            None => {}
        }
    }

    pub(crate) fn fetch_minimized(&mut self, id: WindowId) {
        let here = self.ordinary_workspace();
        let away = self.shell.window(id).is_some_and(|window| {
            window.minimized
                && !window.sticky
                && window.workspace != SCRATCHPAD
                && window.workspace != here
        });
        if away {
            self.send_to_workspace(id, here);
            self.tidy_workspaces();
        }
    }

    /// Takes a window, and the dialogs it is the parent of, to the workspace
    /// at `index` of its display, which is shown with the window focused.
    pub fn move_to_workspace(&mut self, id: WindowId, index: usize) {
        if self.is_stream_window(id) {
            return;
        }
        let Some(&target) = self
            .row_of_window(id)
            .and_then(|row| row.ids()[..row.ordinary()].get(index))
        else {
            return;
        };
        self.send_to_workspace_inner(id, target, false);
        self.show_workspace(target);
        self.focus(Some(id));
        self.tidy_workspaces();
    }

    pub(crate) fn send_to_workspace(&mut self, id: WindowId, target: WorkspaceId) {
        self.send_to_workspace_inner(id, target, true);
    }

    fn workspace_send_direction(&self, id: WindowId, target: WorkspaceId) -> Option<f64> {
        let window = self.shell.window(id)?;
        if window.sticky
            || window.workspace == target
            || !self.shell.workspaces.is_active(window.workspace)
            || self.shell.workspaces.is_active(target)
        {
            return None;
        }
        if let Some(row) = self.shell.workspaces.row_of(window.workspace)
            && let (Some(from_idx), Some(to_idx)) =
                (row.index_of(window.workspace), row.index_of(target))
        {
            return Some(if to_idx < from_idx { -1.0 } else { 1.0 });
        }
        let from_out = self
            .shell
            .workspaces
            .output_of(window.workspace)
            .and_then(|name| self.output_named(name));
        let to_out = self
            .shell
            .workspaces
            .output_of(target)
            .and_then(|name| self.output_named(name));
        match (from_out, to_out) {
            (Some(from), Some(to)) => {
                let from_cx = output_area(&from).loc.x + output_area(&from).size.w / 2;
                let to_cx = output_area(&to).loc.x + output_area(&to).size.w / 2;
                Some(match to_cx.cmp(&from_cx) {
                    std::cmp::Ordering::Less => -1.0,
                    std::cmp::Ordering::Greater => 1.0,
                    std::cmp::Ordering::Equal => 0.0,
                })
            }
            _ => Some(0.0),
        }
    }

    fn send_to_workspace_inner(&mut self, id: WindowId, target: WorkspaceId, animate_exit: bool) {
        let on_stream = self
            .shell
            .window(id)
            .is_some_and(|window| self.shell.workspaces.is_stream(window.workspace));
        if on_stream || self.shell.workspaces.is_stream(target) {
            return;
        }
        let from = self
            .row_of_window(id)
            .map(|row| row.output.clone())
            .and_then(|name| self.output_named(&name));
        let to = self
            .shell
            .workspaces
            .output_of(target)
            .and_then(|name| self.output_named(name));
        let moving = self.family(id);
        let exit_dir =
            (animate_exit && !self.overview_active() && self.shell.workspaces.carried != Some(id))
                .then(|| self.workspace_send_direction(id, target))
                .flatten();
        if let Some(dir) = exit_dir {
            let now = Instant::now();
            let style = self.shell.desktop.animations.effective_style();
            for &member in &moving {
                self.play_exit_snapshot(
                    member,
                    &moving,
                    Kind::WorkspaceSend,
                    |from| from.workspace_sent(dir, style),
                    now,
                );
            }
        }
        for window in &mut self.shell.windows {
            if moving.contains(&window.id) {
                window.workspace = target;
            }
        }
        if let (Some(from), Some(to)) = (from, to)
            && from != to
        {
            for id in moving {
                self.move_between_outputs(id, &from, &to);
            }
        }
    }

    fn move_between_outputs(&mut self, id: WindowId, from: &Output, to: &Output) {
        let from = zones_leave(from);
        self.relocate_window_to(id, Some(from), to);
    }

    pub(crate) fn follow_display(&mut self, id: WindowId) {
        let Some(window) = self.shell.window(id) else {
            return;
        };
        let Some(output) = window
            .filling()
            .cloned()
            .or_else(|| self.output_at(center(window.frame())))
        else {
            return;
        };
        let workspaces = &self.shell.workspaces;
        if window.workspace == SCRATCHPAD {
            for id in self.family(id) {
                self.sync_window_bounds(id);
            }
            return;
        }
        if workspaces.output_of(window.workspace) == Some(output.name().as_str())
            || workspaces.is_stream(window.workspace)
        {
            return;
        }
        let Some(target) = workspaces.row(&output.name()).map(Row::ordinary_active) else {
            return;
        };
        for id in self.family(id) {
            if let Some(window) = self.shell.window_mut(id) {
                window.workspace = target;
            }
            let bounds_changed = self.update_window_bounds(id);
            let caps_changed = self.sync_window_capabilities(id);
            if (bounds_changed || caps_changed)
                && let Some(window) = self.shell.window(id).filter(|window| window.configured())
            {
                window.configure();
            }
        }
        self.tidy_workspaces();
    }

    pub(crate) fn workspace_shortcut(&mut self, target: WorkspaceTarget, moving: bool) {
        let focused = self.focused();
        let row = match (moving, focused) {
            (true, Some(id)) => self.row_of_window(id),
            (true, None) => return,
            (false, _) => self.current_row(),
        };
        let Some(index) = row.and_then(|row| {
            if moving {
                self.move_workspace_index(row, target)
            } else {
                self.workspace_index(row, target)
            }
        }) else {
            return;
        };
        match (moving, focused) {
            (true, Some(id)) => self.move_to_workspace(id, index),
            _ => self.switch_workspace(index),
        }
    }

    pub(crate) fn workspace_index(&self, row: &Row, target: WorkspaceTarget) -> Option<usize> {
        match target {
            WorkspaceTarget::Back => row.before_index(),
            WorkspaceTarget::Empty => self.empty_workspace_index(row),
            target => target.index(row.active_index(), row.count()),
        }
    }

    pub(crate) fn move_workspace_index(&self, row: &Row, target: WorkspaceTarget) -> Option<usize> {
        let ordinary = row.ordinary();
        match target {
            WorkspaceTarget::Back => row.before_index().filter(|&index| index < ordinary),
            WorkspaceTarget::Empty => self.empty_workspace_index(row),
            target => {
                let active = row.index_of(row.ordinary_active()).unwrap_or_default();
                target.index(active, ordinary)
            }
        }
    }

    fn empty_workspace_index(&self, row: &Row) -> Option<usize> {
        row.ids()[..row.ordinary()].iter().position(|&id| {
            !self
                .shell
                .windows
                .iter()
                .any(|window| window.mapped && !window.sticky && window.workspace == id)
        })
    }

    /// The number of a window's workspace on its display, counted from 1.
    pub fn workspace_number(&self, window: &Window) -> usize {
        self.shell
            .workspaces
            .row_of(window.workspace)
            .and_then(|row| row.index_of(window.workspace))
            .map_or(0, |index| index + 1)
    }

    pub(crate) fn output_named(&self, name: &str) -> Option<Output> {
        self.shell
            .outputs
            .iter()
            .find(|output| output.name() == name)
            .cloned()
    }
}

#[cfg(test)]
mod tests;
