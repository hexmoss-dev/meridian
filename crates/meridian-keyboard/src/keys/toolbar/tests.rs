use std::{cell::Cell, rc::Rc};

use meridian_config::groups::Privacy;
use meridian_toolkit::{
    Context,
    surface::{Component, Surface, WindowOptions, window},
    testing::Driver,
};

use super::*;

struct ToolbarHarness {
    gate: ClipboardGate,
    configured: Rc<Cell<bool>>,
    shown: Shown,
    restricted: bool,
    clipboard: Option<ClipboardPage>,
    last_tool: Option<Tool>,
    last_changed: bool,
}

impl Component for ToolbarHarness {
    type Message = Message;

    fn update(&mut self, message: Message) {
        match message {
            Message::Tool(tool) => {
                self.last_tool = Some(tool);
                if self.gate.allows_tool(tool, self.restricted) && tool == Tool::Clipboard {
                    let _ =
                        self.gate
                            .toggle_page(&mut self.shown, Shown::Clipboard, self.restricted);
                }
            }
            Message::Kept => {
                self.last_changed = self.gate.set_enabled(
                    self.configured.get(),
                    &mut self.shown,
                    &mut self.clipboard,
                );
            }
            _ => {}
        }
    }

    fn view(&self, _: &Context) -> Vec<Surface<Message>> {
        let bar = build_tools_row(
            self.restricted,
            self.gate.active(self.restricted),
            self.shown,
            false,
            None,
            drag_handle(),
        );
        vec![window("toolbar", WindowOptions::default(), bar)]
    }
}

#[test]
fn default_off_hides_clipboard_tool_and_blocks_opening() {
    let mut gate = ClipboardGate::new(Privacy::default().clipboard_history);
    let mut shown = Shown::Keys;
    assert!(!gate.active(false));
    assert!(!gate.allows_tool(Tool::Clipboard, false));
    assert_eq!(gate.toggle_page(&mut shown, Shown::Clipboard, false), None);
    assert_eq!(shown, Shown::Keys);
    assert_eq!(
        handle_left_inset(false),
        TOOLBAR_ENDS + 2.0 * (TOOL_WIDTH + TOOL_SPACING)
    );

    let driver = Driver::with_size(580.0, 48.0, |_| ToolbarHarness {
        gate,
        configured: Rc::new(Cell::new(false)),
        shown: Shown::Keys,
        restricted: false,
        clipboard: None,
        last_tool: None,
        last_changed: false,
    });
    assert!(driver.shows(&tr!("keyboard-mode")));
    assert!(driver.shows(&tr!("emoji")));
    assert!(!driver.shows(&tr!("clipboard-history")));
    assert!(driver.shows(&tr!("hide")));

    let mut clipboard = None;
    assert!(!gate.set_enabled(false, &mut shown, &mut clipboard));
}

#[test]
fn enabling_shows_clipboard_tool_and_disabling_closes_open_page() {
    let configured = Rc::new(Cell::new(Privacy::default().clipboard_history));
    let configured_for_harness = Rc::clone(&configured);
    let mut driver = Driver::with_size(580.0, 48.0, |sender| {
        let mut page = ClipboardPage::new(sender);
        page.entries = vec!["copied".to_owned()];
        ToolbarHarness {
            gate: ClipboardGate::new(configured_for_harness.get()),
            configured: configured_for_harness,
            shown: Shown::Keys,
            restricted: false,
            clipboard: Some(page),
            last_tool: None,
            last_changed: false,
        }
    });
    assert!(!driver.shows(&tr!("clipboard-history")));

    configured.set(true);
    driver.sender().send(Message::Kept);
    driver.settle();

    assert!(driver.with(|harness| harness.last_changed));
    assert_eq!(
        handle_left_inset(true),
        TOOLBAR_ENDS + 3.0 * (TOOL_WIDTH + TOOL_SPACING)
    );
    assert!(driver.shows(&tr!("clipboard-history")));
    driver.press(&tr!("clipboard-history"));
    assert_eq!(
        driver.with(|harness| harness.last_tool),
        Some(Tool::Clipboard)
    );
    assert_eq!(driver.with(|harness| harness.shown), Shown::Clipboard);

    configured.set(false);
    driver.sender().send(Message::Kept);
    driver.settle();

    assert!(driver.with(|harness| harness.last_changed));
    assert_eq!(driver.with(|harness| harness.shown), Shown::Keys);
    assert!(driver.with(|harness| harness.clipboard.is_none()));
    assert!(!driver.shows(&tr!("clipboard-history")));
    assert!(!driver.with(|harness| harness.gate.allows_tool(Tool::Clipboard, false)));
}

#[test]
fn restricted_mode_blocks_clipboard_even_when_enabled() {
    let gate = ClipboardGate::new(true);
    let mut shown = Shown::Keys;
    assert!(!gate.active(true));
    assert!(!gate.allows_tool(Tool::Clipboard, true));
    assert_eq!(gate.toggle_page(&mut shown, Shown::Clipboard, true), None);
    assert_eq!(shown, Shown::Keys);

    let driver = Driver::with_size(580.0, 48.0, |_| ToolbarHarness {
        gate,
        configured: Rc::new(Cell::new(true)),
        shown: Shown::Keys,
        restricted: true,
        clipboard: None,
        last_tool: None,
        last_changed: false,
    });
    assert!(driver.shows(&tr!("emoji")));
    assert!(!driver.shows(&tr!("clipboard-history")));
    assert!(driver.shows(&tr!("hide")));
}
