//! What subscribers hear of as it changes: windows, workspaces, displays,
//! layer surfaces, the overview and the lock, each held as last told and
//! compared after every frame, for the kinds anyone hears.

use std::collections::HashMap;

use crate::{
    control::{
        Event, LayerChange, LayerInfo, OutputChange, OutputInfo, Rect, WindowChange, WorkspaceInfo,
    },
    layers::{Layer, layer_geometry, map_of, usable_area},
    shell::output_area,
    state::State,
    window::{Window, WindowId},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct WindowSnapshot {
    states: [bool; 6],
    workspace: u32,
    frame: Rect,
}

#[derive(Debug, Default)]
pub(crate) struct Told {
    windows: Option<HashMap<WindowId, WindowSnapshot>>,
    workspaces: Option<Vec<WorkspaceInfo>>,
    outputs: Option<Vec<OutputInfo>>,
    layers: Option<Vec<LayerInfo>>,
    overview: Option<bool>,
    locked: Option<bool>,
    on_screen_keyboard: Option<Event>,
}

fn window_states(window: &Window) -> [bool; 6] {
    [
        window.maximized(),
        window.minimized,
        window.fullscreen(),
        window.above,
        window.sticky,
        window.attention,
    ]
}

fn diff_window_snapshot(
    before: WindowSnapshot,
    mut now: WindowSnapshot,
    dragging: bool,
) -> (WindowSnapshot, [Option<WindowChange>; 3]) {
    let state = (before.states != now.states).then_some(WindowChange::State);
    let workspace = (before.workspace != now.workspace).then_some(WindowChange::Workspace);
    let frame = if before.frame == now.frame {
        None
    } else if dragging {
        now.frame = before.frame;
        None
    } else {
        Some(WindowChange::Frame)
    };
    (now, [state, workspace, frame])
}

fn same_settled(before: &OutputInfo, output: &OutputInfo) -> bool {
    let OutputInfo {
        name,
        x,
        y,
        width,
        height,
        scale,
        powered,
        primary,
        usable,
        adaptive_sync,
        hdr,
        ten_bit,
        tearing,
        pointer: _,
        pointer_at: _,
        warmth: _,
        app_gamma,
        refresh,
        active_refresh: _,
        seamless_modes,
    } = before;
    name == &output.name
        && x == &output.x
        && y == &output.y
        && width == &output.width
        && height == &output.height
        && scale.to_bits() == output.scale.to_bits()
        && powered == &output.powered
        && primary == &output.primary
        && usable == &output.usable
        && adaptive_sync == &output.adaptive_sync
        && hdr == &output.hdr
        && ten_bit == &output.ten_bit
        && tearing == &output.tearing
        && app_gamma == &output.app_gamma
        && refresh == &output.refresh
        && seamless_modes == &output.seamless_modes
}

fn layer_kind_name(layer: Layer) -> &'static str {
    match layer {
        Layer::Background => "background",
        Layer::Bottom => "bottom",
        Layer::Top => "top",
        Layer::Overlay => "overlay",
    }
}

fn identity(layer: &LayerInfo) -> (&str, &str, &str) {
    (&layer.namespace, &layer.layer, &layer.output)
}

impl State {
    fn hears(&self, kind: &str) -> bool {
        self.subscribers
            .iter()
            .any(|subscriber| subscriber.wants(kind))
    }

    pub(crate) fn tell_changes(&mut self) {
        if self.subscribers.is_empty() {
            self.told = Told::default();
            return;
        }
        let mut events = Vec::new();
        self.tell_windows(&mut events);
        self.tell_workspaces(&mut events);
        self.tell_outputs_changed(&mut events);
        self.tell_layers(&mut events);
        let overview = self.hears("overview").then(|| self.overview_active());
        if let (Some(before), Some(open)) = (self.told.overview, overview)
            && before != open
        {
            events.push(Event::Overview { open });
        }
        self.told.overview = overview;
        let locked = self.hears("lock").then(|| self.locked());
        if let (Some(before), Some(locked)) = (self.told.locked, locked)
            && before != locked
        {
            events.push(Event::Lock { locked });
        }
        self.told.locked = locked;
        self.tell_on_screen_keyboard(&mut events);
        for event in &events {
            self.subscribers
                .retain_mut(|subscriber| subscriber.tell(event));
        }
    }

    fn tell_on_screen_keyboard(&mut self, events: &mut Vec<Event>) {
        if !self.hears("on-screen-keyboard") {
            self.told.on_screen_keyboard = None;
            return;
        }
        if let Some(before) = &self.told.on_screen_keyboard
            && self.on_screen_keyboard_matches(before)
        {
            return;
        }
        let now = self.on_screen_keyboard_event();
        if self.told.on_screen_keyboard.is_some() {
            events.push(now.clone());
        }
        self.told.on_screen_keyboard = Some(now);
    }

    fn window_snapshot(&self, window: &Window) -> WindowSnapshot {
        let frame = window.frame();
        WindowSnapshot {
            states: window_states(window),
            workspace: u32::try_from(self.workspace_number(window)).unwrap_or(1),
            frame: Rect {
                x: frame.loc.x,
                y: frame.loc.y,
                width: frame.size.w,
                height: frame.size.h,
            },
        }
    }

    fn windows_unchanged(&self, told: &HashMap<WindowId, WindowSnapshot>, dragging: bool) -> bool {
        let mut count = 0usize;
        for window in self.shell.windows.iter().filter(|window| window.mapped) {
            count += 1;
            let Some(&before) = told.get(&window.id) else {
                return false;
            };
            let now = self.window_snapshot(window);
            if before.states != now.states
                || before.workspace != now.workspace
                || (!dragging && before.frame != now.frame)
            {
                return false;
            }
        }
        count == told.len()
    }

    fn tell_windows(&mut self, events: &mut Vec<Event>) {
        if !self.hears("window") {
            self.told.windows = None;
            return;
        }
        let dragging = self.seat.pointer.is_grabbed();
        if let Some(told) = &self.told.windows
            && self.windows_unchanged(told, dragging)
        {
            return;
        }
        let Some(mut told) = self.told.windows.take() else {
            let initial = self
                .shell
                .windows
                .iter()
                .filter(|window| window.mapped)
                .map(|window| (window.id, self.window_snapshot(window)))
                .collect();
            self.told.windows = Some(initial);
            return;
        };
        told.retain(|&id, _| self.shell.window(id).is_some_and(|window| window.mapped));
        for window in self.shell.windows.iter().filter(|window| window.mapped) {
            let now = self.window_snapshot(window);
            let Some(&before) = told.get(&window.id) else {
                told.insert(window.id, now);
                continue;
            };
            let (updated, changes) = diff_window_snapshot(before, now, dragging);
            told.insert(window.id, updated);
            if changes.iter().any(Option::is_some) {
                let info = self.window_info(window);
                for change in changes.into_iter().flatten() {
                    events.push(Event::Window {
                        change,
                        window: Box::new(info.clone()),
                    });
                }
            }
        }
        self.told.windows = Some(told);
    }

    fn tell_workspaces(&mut self, events: &mut Vec<Event>) {
        if !self.hears("workspace") {
            self.told.workspaces = None;
            return;
        }
        if let Some(told) = &self.told.workspaces {
            let rows = self.shell.workspaces.rows();
            let unchanged = rows.len() == told.len()
                && rows.iter().zip(told).all(|(row, before)| {
                    before.output == row.output
                        && before.count == row.count()
                        && before.active == row.active_index() + 1
                });
            if unchanged {
                return;
            }
        }
        let now = self.workspace_list();
        if let Some(told) = &self.told.workspaces {
            for row in &now {
                let same = told.iter().any(|before| {
                    (&before.output, before.count, before.active)
                        == (&row.output, row.count, row.active)
                });
                if !same {
                    events.push(Event::Workspace {
                        workspace: row.clone(),
                    });
                }
            }
        }
        self.told.workspaces = Some(now);
    }

    fn outputs_unchanged(&self, told: &[OutputInfo]) -> bool {
        if self.heads.len() != told.len() {
            return false;
        }
        let primary = self.primary_output();
        self.heads.iter().zip(told).all(|(head, before)| {
            let output = &head.output;
            let (area, usable) = if self.enabled(output) {
                (output_area(output), usable_area(output))
            } else {
                Default::default()
            };
            output.has_name(&before.name)
                && before.x == area.loc.x
                && before.y == area.loc.y
                && before.width == area.size.w
                && before.height == area.size.h
                && before.scale.to_bits() == output.current_scale().to_bits()
                && before.powered == self.lit(output)
                && before.primary == (primary.as_ref() == Some(output))
                && before.usable
                    == Rect {
                        x: usable.loc.x,
                        y: usable.loc.y,
                        width: usable.size.w,
                        height: usable.size.h,
                    }
                && before.adaptive_sync == head.refresh_following
                && before.hdr == (self.backend.hdr(output) == Some(true))
                && before.ten_bit == (self.backend.ten_bit(output) == Some(true))
                && before.tearing == self.shell.tearing(output)
                && before.app_gamma == self.gamma.held(output)
        })
    }

    fn tell_outputs_changed(&mut self, events: &mut Vec<Event>) {
        if !self.hears("output") {
            self.told.outputs = None;
            return;
        }
        if let Some(told) = &self.told.outputs
            && self.outputs_unchanged(told)
        {
            return;
        }
        let now = self.outputs_info();
        if let Some(told) = &self.told.outputs {
            let tell = |change, output: &OutputInfo| Event::Output {
                change,
                output: Box::new(output.clone()),
            };
            for output in &now {
                match told.iter().find(|before| before.name == output.name) {
                    None => events.push(tell(OutputChange::Added, output)),
                    Some(before) if !same_settled(before, output) => {
                        events.push(tell(OutputChange::Changed, output));
                    }
                    Some(_) => {}
                }
            }
            for before in told {
                if !now.iter().any(|output| output.name == before.name) {
                    events.push(tell(OutputChange::Removed, before));
                }
            }
        }
        self.told.outputs = Some(now);
    }

    fn layers_unchanged(&self, told: &[LayerInfo]) -> bool {
        let mut iter = told.iter();
        for output in &self.shell.outputs {
            let map = map_of(output);
            for layer in map.layers() {
                if layer_geometry(layer).is_none() {
                    continue;
                }
                let Some(before) = iter.next() else {
                    return false;
                };
                if before.namespace != layer.namespace()
                    || before.layer != layer_kind_name(layer.layer())
                    || !output.has_name(&before.output)
                {
                    return false;
                }
            }
        }
        iter.next().is_none()
    }

    fn tell_layers(&mut self, events: &mut Vec<Event>) {
        if !self.hears("layer") {
            self.told.layers = None;
            return;
        }
        if let Some(told) = &self.told.layers
            && self.layers_unchanged(told)
        {
            return;
        }
        let now = self.layers_info();
        if let Some(told) = &self.told.layers {
            let tell = |change, layer: &LayerInfo| Event::Layer {
                change,
                layer: layer.clone(),
            };
            for layer in &now {
                if !told
                    .iter()
                    .any(|before| identity(before) == identity(layer))
                {
                    events.push(tell(LayerChange::Mapped, layer));
                }
            }
            for before in told {
                if !now.iter().any(|layer| identity(layer) == identity(before)) {
                    events.push(tell(LayerChange::Unmapped, before));
                }
            }
        }
        self.told.layers = Some(now);
    }

    pub(crate) fn events_of_now(&mut self) -> Vec<Event> {
        let windows = self
            .windows_info(None)
            .into_iter()
            .map(|window| Event::Window {
                change: WindowChange::Open,
                window: Box::new(window),
            });
        let workspaces = self
            .workspace_list()
            .into_iter()
            .map(|workspace| Event::Workspace { workspace });
        let outputs = self.outputs_info().into_iter().map(|output| Event::Output {
            change: OutputChange::Added,
            output: Box::new(output),
        });
        let layers = self.layers_info().into_iter().map(|layer| Event::Layer {
            change: LayerChange::Mapped,
            layer,
        });
        let mut events: Vec<Event> = windows
            .chain(workspaces)
            .chain(outputs)
            .chain(layers)
            .collect();
        let (layouts, active) = self.keyboard_layouts_now();
        events.extend([
            Event::KeyboardLayout {
                short: self.shell.desktop.input.layout.short_names(&layouts),
                layouts,
                active,
            },
            Event::Overview {
                open: self.overview_active(),
            },
            Event::Lock {
                locked: self.locked(),
            },
            self.on_screen_keyboard_event(),
        ]);
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_output() -> OutputInfo {
        OutputInfo {
            name: "DP-1".to_owned(),
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            scale: 1.0,
            powered: true,
            primary: true,
            usable: Rect {
                x: 0,
                y: 0,
                width: 1920,
                height: 1040,
            },
            adaptive_sync: false,
            hdr: false,
            ten_bit: false,
            tearing: false,
            pointer: false,
            pointer_at: None,
            warmth: 6500,
            app_gamma: false,
            refresh: None,
            active_refresh: None,
            seamless_modes: Vec::new(),
        }
    }

    #[test]
    fn same_settled_ignores_ephemeral_fields_and_detects_settled_changes() {
        let base = sample_output();
        let ephemeral = OutputInfo {
            pointer: true,
            pointer_at: Some((400, 300)),
            warmth: 4200,
            ..base.clone()
        };
        assert!(same_settled(&base, &ephemeral));

        let scale_changed = OutputInfo {
            scale: 1.5,
            ..base.clone()
        };
        assert!(!same_settled(&base, &scale_changed));

        let hdr_changed = OutputInfo {
            hdr: true,
            ..base.clone()
        };
        assert!(!same_settled(&base, &hdr_changed));

        let gamma_changed = OutputInfo {
            app_gamma: true,
            ..base
        };
        assert!(!same_settled(&sample_output(), &gamma_changed));
    }

    #[test]
    fn diff_window_snapshot_tracks_changes_and_defers_frame_while_dragging() {
        let before = WindowSnapshot {
            states: [false; 6],
            workspace: 1,
            frame: Rect {
                x: 10,
                y: 20,
                width: 400,
                height: 300,
            },
        };
        let moved = WindowSnapshot {
            frame: Rect {
                x: 80,
                y: 90,
                width: 400,
                height: 300,
            },
            ..before
        };

        let (kept, during_drag) = diff_window_snapshot(before, moved, true);
        assert_eq!(kept.frame, before.frame);
        assert_eq!(during_drag, [None, None, None]);

        let (settled, after_drag) = diff_window_snapshot(kept, moved, false);
        assert_eq!(settled.frame, moved.frame);
        assert_eq!(after_drag, [None, None, Some(WindowChange::Frame)]);

        let maximized = WindowSnapshot {
            states: [true, false, false, false, false, false],
            workspace: 2,
            ..settled
        };
        let (_, changes) = diff_window_snapshot(settled, maximized, false);
        assert_eq!(
            changes,
            [
                Some(WindowChange::State),
                Some(WindowChange::Workspace),
                None
            ]
        );
    }
}
