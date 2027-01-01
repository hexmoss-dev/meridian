use std::time::{Duration, Instant};

use meridian_canvas::{Edit, FontId, ImageId, NodeData};
use meridian_style::Style;
use meridian_text::{FontData, Typesetter};

use super::{HandleKind, TextAction};
use crate::{
    WidgetAccess, WidgetInput, WidgetLayout,
    app::Context as AppContext,
    code_editor::{CodeEditorHandle, CodePos, code_editor},
    draw::{DrawMode, Drawing, Fonts, Ids, Pictures, TouchOverlay},
    entry::Secret,
    haptics::Haptic,
    input::LONG_PRESS,
    menu::{MenuItem, menu},
    rich_text::{RichRun, rich_text},
    seat::Input,
    surface::{Component, Showing, Surface, WindowOptions, WindowSurface, window},
    testing::Driver,
    tree::{Node, Place, Shown},
    view::{Axis, Finger, Modifiers, View, empty, entry, label, password_entry, scroll},
};

struct NoFonts;
impl Fonts for NoFonts {
    fn font(&mut self, _: &mut Typesetter, _: &FontData, _: &[i16]) -> Option<FontId> {
        None
    }
}

struct NoPictures;
impl Pictures for NoPictures {
    fn picture(
        &mut self,
        _: &std::path::Path,
        _: (f32, f32),
        _: bool,
    ) -> Option<(ImageId, (u32, u32))> {
        None
    }
}

const F1: Finger = Finger::Touch(1);

#[derive(Debug, Clone, PartialEq)]
enum Msg {
    Edited(String),
    CustomMenu,
}

fn down(x: f32, y: f32) -> Input {
    Input::Down {
        by: F1,
        x,
        y,
        keys: Modifiers::default(),
    }
}

fn moved(x: f32, y: f32) -> Input {
    Input::Moved { by: F1, x, y }
}

fn up() -> Input {
    Input::Up { by: F1 }
}

fn tap<C: Component + 'static>(driver: &mut Driver<C>, (x, y): (f32, f32), t: &mut Instant) {
    driver.touch_event(&down(x, y), *t);
    *t += Duration::from_millis(30);
    driver.touch_event(&up(), *t);
}

fn double_tap_hold<C: Component + 'static>(
    driver: &mut Driver<C>,
    (x, y): (f32, f32),
    t: &mut Instant,
) {
    tap(driver, (x, y), t);
    *t += Duration::from_millis(60);
    driver.touch_event(&down(x, y), *t);
}

fn long_press_hold<C: Component + 'static>(
    driver: &mut Driver<C>,
    (x, y): (f32, f32),
    t: &mut Instant,
) {
    driver.touch_event(&down(x, y), *t);
    *t += LONG_PRESS + Duration::from_millis(10);
    let _ = driver.tick_at(*t);
}

fn tap_bar_action<C: Component + 'static>(
    driver: &mut Driver<C>,
    action: TextAction,
    t: &mut Instant,
) {
    let rect = driver
        .touch_bar()
        .expect("touch action bar visible")
        .actions
        .iter()
        .find(|item| item.action == action)
        .unwrap_or_else(|| panic!("action {action:?} missing from touch bar"))
        .rect;
    let center = (rect.x + rect.width * 0.5, rect.y + rect.height * 0.5);
    tap(driver, center, t);
}

fn handle_center<C: Component + 'static>(driver: &Driver<C>, kind: HandleKind) -> (f32, f32) {
    driver
        .touch_handles()
        .iter()
        .find(|h| h.kind == kind)
        .unwrap_or_else(|| panic!("handle {kind:?} not visible: {:?}", driver.touch_handles()))
        .center
}

fn find_node<'a, M>(node: &'a Node<M>, pred: &impl Fn(&Node<M>) -> bool) -> Option<&'a Node<M>> {
    if pred(node) {
        return Some(node);
    }
    node.children.iter().find_map(|c| find_node(c, pred))
}

fn entry_caret_and_sel<M>(root: &Node<M>) -> (usize, Option<String>) {
    let node = find_node(root, &|n| matches!(n.shown, Shown::Entry(_))).expect("entry node");
    let Shown::Entry(field) = &node.shown else {
        unreachable!();
    };
    (field.selection().start, field.selected_text())
}

fn label_sel<M>(root: &Node<M>) -> Option<String> {
    let node = find_node(
        root,
        &|n| matches!(&n.shown, Shown::Label(t) if t.label.selectable),
    )?;
    let Shown::Label(text) = &node.shown else {
        return None;
    };
    text.selected_text()
}

fn rich_sel<M>(root: &Node<M>) -> Option<String> {
    let node = find_node(
        root,
        &|n| matches!(&n.shown, Shown::RichText(r) if r.spec.selectable),
    )?;
    let Shown::RichText(rich) = &node.shown else {
        return None;
    };
    rich.selected_text()
}

fn scroll_offset<M>(root: &Node<M>) -> f32 {
    let node = find_node(root, &|n| matches!(n.shown, Shown::Scroll(_))).expect("scroll node");
    let Shown::Scroll(scrolled) = &node.shown else {
        unreachable!();
    };
    scrolled.offset
}

fn has_open_popover<M>(node: &Node<M>) -> bool {
    node.popover.is_some() || node.children.iter().any(has_open_popover)
}

fn bar_actions<C: Component + 'static>(driver: &Driver<C>) -> Vec<TextAction> {
    driver
        .touch_bar()
        .map(|bar| bar.actions.iter().map(|a| a.action).collect())
        .unwrap_or_default()
}

struct EntryApp {
    text: String,
    read_only: bool,
    secret: bool,
    custom_menu: bool,
    top_pad: f32,
}

impl Component for EntryApp {
    type Message = Msg;

    fn update(&mut self, message: Msg) {
        if let Msg::Edited(next) = message {
            self.text = next;
        }
    }

    fn view(&self, _: &AppContext) -> Vec<Surface<Msg>> {
        let mut field: View<Msg> = if self.secret {
            password_entry(&Secret::from(self.text.as_str()))
                .accessible_name("Field")
                .on_input(|s| Msg::Edited(s.as_str().to_owned()))
                .into()
        } else {
            let mut input = entry(&self.text)
                .accessible_name("Field")
                .on_input(Msg::Edited);
            if self.read_only {
                input = input.read_only();
            }
            input.into()
        };
        if self.custom_menu {
            field = field.context_menu(|| menu([vec![MenuItem::new("Custom", Msg::CustomMenu)]]));
        }
        let body: View<Msg> = crate::column![
            empty().min_size(0.0, self.top_pad),
            field.min_size(360.0, 36.0),
            empty().min_size(0.0, 200.0),
        ]
        .padding(crate::view::Insets {
            top: 0.0,
            right: 20.0,
            bottom: 0.0,
            left: 20.0,
        })
        .into();
        vec![window(0, WindowOptions::new().size(440, 320), body)]
    }
}

struct CodeApp {
    handle: CodeEditorHandle,
    read_only: bool,
}

impl Component for CodeApp {
    type Message = Msg;

    fn update(&mut self, _: Msg) {}

    fn view(&self, _: &AppContext) -> Vec<Surface<Msg>> {
        let editor = code_editor(&self.handle)
            .read_only(self.read_only)
            .show_line_numbers(true)
            .min_size(360.0, 140.0);
        let body: View<Msg> = crate::column![empty().min_size(0.0, 80.0), editor]
            .padding(crate::view::Insets {
                top: 0.0,
                right: 20.0,
                bottom: 0.0,
                left: 20.0,
            })
            .into();
        vec![window(0, WindowOptions::new().size(440, 320), body)]
    }
}

struct ReadOnlyTextApp {
    rich: bool,
    scrollable: bool,
}

impl Component for ReadOnlyTextApp {
    type Message = Msg;

    fn update(&mut self, _: Msg) {}

    fn view(&self, _: &AppContext) -> Vec<Surface<Msg>> {
        let widget: View<Msg> = if self.rich {
            rich_text([RichRun::text("alpha beta gamma delta")])
                .selectable(true)
                .align(crate::view::Align::Start, crate::view::Align::Center)
                .into()
        } else {
            label("alpha beta gamma delta")
                .selectable()
                .align(crate::view::Align::Start, crate::view::Align::Center)
                .into()
        };
        let body: View<Msg> = if self.scrollable {
            scroll(
                Axis::Down,
                crate::column![
                    empty().min_size(0.0, 60.0),
                    widget.min_size(320.0, 40.0),
                    empty().min_size(320.0, 600.0),
                ],
            )
            .min_size(360.0, 200.0)
            .into()
        } else {
            crate::column![
                empty().min_size(0.0, 80.0),
                widget.min_size(320.0, 40.0),
                empty().min_size(0.0, 120.0),
            ]
            .padding(crate::view::Insets {
                top: 0.0,
                right: 20.0,
                bottom: 0.0,
                left: 20.0,
            })
            .into()
        };
        vec![window(0, WindowOptions::new().size(440, 320), body)]
    }
}

#[test]
fn single_touch_tap_caret_handle_drag_loupe_and_auto_hide() {
    let mut driver = Driver::with_size(440.0, 320.0, |_| EntryApp {
        text: "alpha beta gamma".into(),
        read_only: false,
        secret: false,
        custom_menu: false,
        top_pad: 80.0,
    });
    let mut t = Instant::now();

    // Pointer click never shows touch handles.
    driver.click_at(60.0, 98.0);
    assert_eq!(driver.touch_handles(), [] as [super::VisibleHandle; 0]);
    assert_eq!(driver.text_loupe(), None);

    // Single touch tap reveals one draggable caret handle and no floating bar.
    tap(&mut driver, (48.0, 98.0), &mut t);
    assert_eq!(driver.touch_handles().len(), 1);
    assert_eq!(driver.touch_handles()[0].kind, HandleKind::Caret);
    assert!(driver.touch_bar().is_none());
    let (caret_before, _) = entry_caret_and_sel(driver.primary_root());
    let handle_pt = handle_center(&driver, HandleKind::Caret);

    // Dragging the caret handle moves the caret and emits live loupe coordinates.
    t += Duration::from_millis(500);
    driver.touch_event(&down(handle_pt.0, handle_pt.1), t);
    let loupe_start = driver.text_loupe().expect("loupe active on caret grab");
    assert!(loupe_start.2 > 0.0);
    t += Duration::from_millis(20);
    driver.touch_event(&moved(handle_pt.0 + 70.0, handle_pt.1), t);
    let loupe_moved = driver.text_loupe().expect("loupe updates during drag");
    assert!(loupe_moved.0 > loupe_start.0);
    let (caret_after, sel) = entry_caret_and_sel(driver.primary_root());
    assert!(caret_after > caret_before);
    assert_eq!(sel, None);

    // Lifting hides the loupe and keeps the caret handle visible.
    t += Duration::from_millis(20);
    driver.touch_event(&up(), t);
    assert_eq!(driver.text_loupe(), None);
    assert_eq!(driver.touch_handles().len(), 1);
    assert!(driver.touch_bar().is_none());

    // Tapping the caret handle shows compact Paste / Select All bar.
    let updated_pt = handle_center(&driver, HandleKind::Caret);
    t += Duration::from_millis(500);
    tap(&mut driver, updated_pt, &mut t);
    assert_eq!(
        bar_actions(&driver),
        vec![TextAction::Paste, TextAction::SelectAll]
    );

    // Typing auto-hides the caret handle and floating bar.
    driver.shortcut("a");
    assert_eq!(driver.touch_handles(), [] as [super::VisibleHandle; 0]);
    assert!(driver.touch_bar().is_none());
    assert_eq!(driver.text_loupe(), None);

    // Scrolling also auto-hides the caret handle and floating bar.
    t += Duration::from_millis(500);
    tap(&mut driver, (48.0, 98.0), &mut t);
    assert_eq!(driver.touch_handles().len(), 1);
    driver.touch_event(
        &Input::Scroll {
            dx: 0.0,
            dy: 20.0,
            notches: false,
            keys: Modifiers::default(),
            source: crate::view::ScrollSource::Finger,
        },
        t,
    );
    assert_eq!(driver.touch_handles(), [] as [super::VisibleHandle; 0]);
    assert!(driver.touch_bar().is_none());

    // Touch cancel clears active loupe during handle drag.
    t += Duration::from_millis(500);
    tap(&mut driver, (48.0, 98.0), &mut t);
    let cancel_pt = handle_center(&driver, HandleKind::Caret);
    t += Duration::from_millis(500);
    driver.touch_event(&down(cancel_pt.0, cancel_pt.1), t);
    assert!(driver.text_loupe().is_some());
    driver.touch_event(&Input::Cancelled, t);
    assert_eq!(driver.text_loupe(), None);
}

#[test]
fn touch_double_tap_word_drag_loupe_and_floating_bar_actions() {
    let mut driver = Driver::with_size(440.0, 320.0, |_| EntryApp {
        text: "alpha beta gamma".into(),
        read_only: false,
        secret: false,
        custom_menu: false,
        top_pad: 80.0,
    });
    let mut t = Instant::now();
    driver.set_clipboard_text(Some("ZAP"));

    // Double-tap on "beta" selects word, fires haptic, and drives loupe while held.
    double_tap_hold(&mut driver, (85.0, 98.0), &mut t);
    assert_eq!(driver.take_haptics(), vec![Haptic::Press]);
    assert_eq!(
        entry_caret_and_sel(driver.primary_root()).1.as_deref(),
        Some("beta")
    );
    let loupe_word = driver
        .text_loupe()
        .expect("loupe shown while word-dragging");
    assert!(loupe_word.2 > 0.0);

    // Sliding right while finger stays down extends word-by-word, keeping anchor word.
    t += Duration::from_millis(20);
    driver.touch_event(&moved(140.0, 98.0), t);
    assert_eq!(
        entry_caret_and_sel(driver.primary_root()).1.as_deref(),
        Some("beta gamma")
    );
    let loupe_ext = driver.text_loupe().expect("loupe moves with selection");
    assert!(loupe_ext.0 > loupe_word.0);

    // Sliding left past anchor word extends backward while keeping anchor word selected.
    t += Duration::from_millis(20);
    driver.touch_event(&moved(36.0, 98.0), t);
    assert_eq!(
        entry_caret_and_sel(driver.primary_root()).1.as_deref(),
        Some("alpha beta")
    );

    // Lifting hides loupe, reveals Start + End handles and Cut/Copy/Paste/Select All bar above.
    t += Duration::from_millis(20);
    driver.touch_event(&up(), t);
    assert_eq!(driver.text_loupe(), None);
    let kinds: Vec<_> = driver.touch_handles().iter().map(|h| h.kind).collect();
    assert_eq!(kinds, vec![HandleKind::Start, HandleKind::End]);
    assert_eq!(
        bar_actions(&driver),
        vec![
            TextAction::Cut,
            TextAction::Copy,
            TextAction::Paste,
            TextAction::SelectAll,
        ]
    );
    let bar = driver.touch_bar().expect("bar visible");
    assert!(
        bar.rect.y < 80.0,
        "bar should sit above selection when room allows"
    );
    assert!(bar.rect.x >= 0.0 && bar.rect.x + bar.rect.width <= 440.0);

    // Tapping Copy copies selection and closes floating bar.
    t += Duration::from_millis(50);
    tap_bar_action(&mut driver, TextAction::Copy, &mut t);
    assert_eq!(driver.clipboard_text(), Some("alpha beta"));
    assert!(driver.touch_bar().is_none());

    // Re-open bar via Select All -> Cut -> Paste flow.
    t += Duration::from_millis(500);
    double_tap_hold(&mut driver, (42.0, 98.0), &mut t);
    t += Duration::from_millis(20);
    driver.touch_event(&up(), t);
    tap_bar_action(&mut driver, TextAction::Cut, &mut t);
    assert_eq!(driver.clipboard_text(), Some("alpha"));
    assert_eq!(driver.with(|a| a.text.clone()), " beta gamma");
    assert!(driver.touch_bar().is_none());

    // Tap caret at start (before leading space) -> tap caret handle -> Paste inserts clipboard.
    t += Duration::from_millis(500);
    tap(&mut driver, (21.0, 98.0), &mut t);
    let caret_pt = handle_center(&driver, HandleKind::Caret);
    t += Duration::from_millis(500);
    tap(&mut driver, caret_pt, &mut t);
    tap_bar_action(&mut driver, TextAction::Paste, &mut t);
    assert_eq!(driver.with(|a| a.text.clone()), "alpha beta gamma");
}

#[test]
fn dragging_selection_handles_swaps_start_and_end_cleanly() {
    let mut driver = Driver::with_size(440.0, 320.0, |_| EntryApp {
        text: "alpha beta gamma".into(),
        read_only: false,
        secret: false,
        custom_menu: false,
        top_pad: 80.0,
    });
    let mut t = Instant::now();
    double_tap_hold(&mut driver, (85.0, 98.0), &mut t);
    t += Duration::from_millis(20);
    driver.touch_event(&up(), t);
    assert_eq!(
        entry_caret_and_sel(driver.primary_root()).1.as_deref(),
        Some("beta")
    );

    // Grab Start handle and drag far right past End handle.
    let start_pt = handle_center(&driver, HandleKind::Start);
    let end_pt = handle_center(&driver, HandleKind::End);
    t += Duration::from_millis(50);
    driver.touch_event(&down(start_pt.0, start_pt.1), t);
    assert!(
        driver.touch_bar().is_none(),
        "bar hides while dragging handle"
    );
    assert!(driver.text_loupe().is_some());

    t += Duration::from_millis(20);
    driver.touch_event(&moved(end_pt.0 + 70.0, start_pt.1), t);
    let swapped = entry_caret_and_sel(driver.primary_root())
        .1
        .expect("selection stays non-empty after crossing");
    assert!(
        swapped.contains("gamma") || swapped.contains("gam"),
        "expected selection past old end, got {swapped:?}"
    );
    t += Duration::from_millis(20);
    driver.touch_event(&up(), t);
    assert_eq!(driver.text_loupe(), None);
    assert!(driver.touch_bar().is_some(), "bar re-shows on lift");
}

#[test]
fn touch_long_press_selects_word_unless_custom_context_menu_wins() {
    let mut plain = Driver::with_size(440.0, 320.0, |_| EntryApp {
        text: "alpha beta gamma".into(),
        read_only: false,
        secret: false,
        custom_menu: false,
        top_pad: 80.0,
    });
    let mut t = Instant::now();
    long_press_hold(&mut plain, (85.0, 98.0), &mut t);
    assert_eq!(plain.take_haptics(), vec![Haptic::Press]);
    assert_eq!(
        entry_caret_and_sel(plain.primary_root()).1.as_deref(),
        Some("beta")
    );
    assert!(plain.text_loupe().is_some());
    t += Duration::from_millis(20);
    plain.touch_event(&up(), t);
    assert_eq!(plain.text_loupe(), None);
    assert_eq!(plain.touch_handles().len(), 2);
    assert!(plain.touch_bar().is_some());

    // With custom `.context_menu(...)`, long-press opens the app menu, while double-tap still selects.
    let mut custom = Driver::with_size(440.0, 320.0, |_| EntryApp {
        text: "alpha beta gamma".into(),
        read_only: false,
        secret: false,
        custom_menu: true,
        top_pad: 80.0,
    });
    let mut t = Instant::now();
    long_press_hold(&mut custom, (85.0, 98.0), &mut t);
    assert!(has_open_popover(custom.primary_root()));
    assert_eq!(entry_caret_and_sel(custom.primary_root()).1, None);
    custom.touch_event(&up(), t);

    // Dismiss custom popover and verify double-tap still triggers word selection.
    custom.shortcut("Escape");
    t += Duration::from_millis(500);
    double_tap_hold(&mut custom, (85.0, 98.0), &mut t);
    t += Duration::from_millis(20);
    custom.touch_event(&up(), t);
    assert_eq!(
        entry_caret_and_sel(custom.primary_root()).1.as_deref(),
        Some("beta")
    );
    assert_eq!(custom.touch_handles().len(), 2);
}

#[test]
fn plain_touch_drag_scrolls_container_without_selecting() {
    let mut driver = Driver::with_size(440.0, 320.0, |_| ReadOnlyTextApp {
        rich: false,
        scrollable: true,
    });
    let mut t = Instant::now();
    driver.touch_event(&down(80.0, 80.0), t);
    t += Duration::from_millis(20);
    driver.touch_event(&moved(80.0, 50.0), t);
    t += Duration::from_millis(20);
    driver.touch_event(&moved(80.0, 10.0), t);
    t += Duration::from_millis(20);
    driver.touch_event(&up(), t);

    assert!(
        scroll_offset(driver.primary_root()) > 0.0,
        "plain touch drag must scroll"
    );
    assert_eq!(label_sel(driver.primary_root()), None);
    assert_eq!(driver.touch_handles(), [] as [super::VisibleHandle; 0]);
    assert!(driver.touch_bar().is_none());
    assert_eq!(driver.text_loupe(), None);
}

#[test]
fn touch_selection_works_on_code_editor_and_respects_read_only() {
    let handle = CodeEditorHandle::from_str("alpha beta\ngamma delta");
    let mut driver = Driver::with_size(440.0, 320.0, |_| CodeApp {
        handle: handle.clone(),
        read_only: false,
    });
    let mut t = Instant::now();

    // Single tap shows caret handle and dragging moves cursor with loupe.
    tap(&mut driver, (90.0, 95.0), &mut t);
    assert_eq!(driver.touch_handles().len(), 1);
    assert_eq!(driver.touch_handles()[0].kind, HandleKind::Caret);
    let caret_before = handle.cursor();
    let handle_pt = handle_center(&driver, HandleKind::Caret);
    t += Duration::from_millis(500);
    driver.touch_event(&down(handle_pt.0, handle_pt.1), t);
    assert!(driver.text_loupe().is_some());
    t += Duration::from_millis(20);
    driver.touch_event(&moved(handle_pt.0 + 40.0, handle_pt.1 + 20.0), t);
    assert_ne!(handle.cursor(), caret_before);
    driver.touch_event(&up(), t);
    assert_eq!(driver.text_loupe(), None);

    // Double-tap selects word and shows Cut/Copy/Paste/Select All bar.
    t += Duration::from_millis(500);
    double_tap_hold(&mut driver, (105.0, 95.0), &mut t);
    t += Duration::from_millis(20);
    driver.touch_event(&up(), t);
    assert!(handle.selected_text().is_some());
    assert_eq!(
        bar_actions(&driver),
        vec![
            TextAction::Cut,
            TextAction::Copy,
            TextAction::Paste,
            TextAction::SelectAll,
        ]
    );
    tap_bar_action(&mut driver, TextAction::SelectAll, &mut t);
    assert_eq!(
        handle.selected_text().as_deref(),
        Some("alpha beta\ngamma delta")
    );
    assert_eq!(
        bar_actions(&driver),
        vec![
            TextAction::Cut,
            TextAction::Copy,
            TextAction::Paste,
            TextAction::SelectAll,
        ]
    );
    tap_bar_action(&mut driver, TextAction::Copy, &mut t);
    assert_eq!(driver.clipboard_text(), Some("alpha beta\ngamma delta"));
    assert!(driver.touch_bar().is_none());

    // Read-only code editor omits caret handle on single tap and omits Cut/Paste in bar.
    let ro_handle = CodeEditorHandle::from_str("hello world");
    let mut ro = Driver::with_size(440.0, 320.0, |_| CodeApp {
        handle: ro_handle.clone(),
        read_only: true,
    });
    let mut rt = Instant::now();
    tap(&mut ro, (90.0, 95.0), &mut rt);
    assert_eq!(ro.touch_handles(), [] as [super::VisibleHandle; 0]);
    rt += Duration::from_millis(500);
    long_press_hold(&mut ro, (90.0, 95.0), &mut rt);
    rt += Duration::from_millis(20);
    ro.touch_event(&up(), rt);
    assert_ne!(ro_handle.cursor(), CodePos::new(99, 0));
    assert!(ro_handle.selected_text().is_some());
    assert_eq!(
        bar_actions(&ro),
        vec![TextAction::Copy, TextAction::SelectAll]
    );
}

#[test]
fn touch_selection_works_on_selectable_label_rich_text_and_password_entry() {
    // Selectable label: no caret handle on tap, word selection + Copy/SelectAll on long-press.
    let mut lbl = Driver::with_size(440.0, 320.0, |_| ReadOnlyTextApp {
        rich: false,
        scrollable: false,
    });
    let mut t = Instant::now();
    tap(&mut lbl, (45.0, 96.0), &mut t);
    assert_eq!(lbl.touch_handles(), [] as [super::VisibleHandle; 0]);
    t += Duration::from_millis(500);
    long_press_hold(&mut lbl, (35.0, 96.0), &mut t);
    t += Duration::from_millis(20);
    lbl.touch_event(&moved(80.0, 96.0), t);
    t += Duration::from_millis(20);
    lbl.touch_event(&up(), t);
    assert_eq!(label_sel(lbl.primary_root()).as_deref(), Some("alpha beta"));
    assert_eq!(
        bar_actions(&lbl),
        vec![TextAction::Copy, TextAction::SelectAll]
    );
    tap_bar_action(&mut lbl, TextAction::Copy, &mut t);
    assert_eq!(lbl.clipboard_text(), Some("alpha beta"));

    // Selectable rich_text: double-tap selects word and shows Copy/SelectAll bar.
    let mut rich = Driver::with_size(440.0, 320.0, |_| ReadOnlyTextApp {
        rich: true,
        scrollable: false,
    });
    let mut t = Instant::now();
    double_tap_hold(&mut rich, (45.0, 96.0), &mut t);
    t += Duration::from_millis(20);
    rich.touch_event(&up(), t);
    assert_eq!(rich_sel(rich.primary_root()).as_deref(), Some("alpha"));
    assert_eq!(rich.touch_handles().len(), 2);
    assert_eq!(
        bar_actions(&rich),
        vec![TextAction::Copy, TextAction::SelectAll]
    );
    // Tap outside dismisses selection, handles, and bar.
    t += Duration::from_millis(100);
    tap(&mut rich, (400.0, 280.0), &mut t);
    assert_eq!(rich_sel(rich.primary_root()), None);
    assert_eq!(rich.touch_handles(), [] as [super::VisibleHandle; 0]);
    assert!(rich.touch_bar().is_none());

    // Password entry never offers Cut or Copy on floating touch bar.
    let mut secret = Driver::with_size(440.0, 320.0, |_| EntryApp {
        text: "hunter2".into(),
        read_only: false,
        secret: true,
        custom_menu: false,
        top_pad: 80.0,
    });
    let mut t = Instant::now();
    double_tap_hold(&mut secret, (45.0, 98.0), &mut t);
    t += Duration::from_millis(20);
    secret.touch_event(&up(), t);
    assert_eq!(
        bar_actions(&secret),
        vec![TextAction::Paste, TextAction::SelectAll]
    );
}

fn test_drawing<'a>(
    typesetter: &'a mut Typesetter,
    fonts: &'a mut NoFonts,
    pictures: &'a mut NoPictures,
    ids: &'a mut Ids,
    edits: &'a mut Vec<Edit>,
    style: &Style,
) -> Drawing<'a> {
    Drawing {
        typesetter,
        fonts,
        pictures,
        ids,
        edits,
        signals: [style.success.color, style.warning.color, style.error.color],
        foreground: style.card.foreground,
        ground: style.dialog.background,
        focus_ring: style.focus_ring(),
        selection: style.selection(),
        link: style.accent.color,
        default_link: style.accent.color,
        transition: None,
        recolor: None,
        parent_fade: None,
        held: false,
        hover_revealed: false,
        afresh: false,
        leaving: crate::draw::Leaving::Allowed,
        mode: DrawMode::default(),
        scale: 1.0,
        now: Instant::now(),
        blinks_until: None,
        surface: None,
    }
}

#[test]
fn floating_bar_flips_below_near_top_edge_and_overlay_draws_and_cleans_up() {
    let mut driver = Driver::with_size(440.0, 320.0, |_| EntryApp {
        text: "alpha beta".into(),
        read_only: false,
        secret: false,
        custom_menu: false,
        top_pad: 2.0,
    });
    let mut t = Instant::now();
    double_tap_hold(&mut driver, (45.0, 18.0), &mut t);
    t += Duration::from_millis(20);
    driver.touch_event(&up(), t);
    let bar = driver.touch_bar().expect("bar visible");
    assert!(
        bar.rect.y > 30.0,
        "bar near top edge must flip below selection"
    );
    assert!(bar.rect.y + bar.rect.height <= 320.0);

    let mut typesetter = meridian_text::Typesetter::default();
    let style = Style::new(meridian_style::Choices::default());
    let mut ids = Ids::default();
    let mut overlay = TouchOverlay::default();
    let mut dummy = Node::new(empty::<()>().min_size(440.0, 320.0));
    dummy.allocate_root(
        Place {
            x: 0.0,
            y: 0.0,
            width: 440.0,
            height: 320.0,
        },
        &mut typesetter,
    );
    let mut fonts = NoFonts;
    let mut pictures = NoPictures;
    let mut edits = Vec::new();
    let handles = driver.touch_handles().to_vec();
    let bar_layout = driver.touch_bar().cloned();
    let bar_node = bar_layout.as_ref().map(|b| {
        let mut node = Node::new(super::touch::build_touch_bar_view(&[
            TextAction::Copy,
            TextAction::SelectAll,
        ]));
        node.allocate_root(
            Place {
                x: b.rect.x,
                y: b.rect.y,
                width: b.rect.width,
                height: b.rect.height,
            },
            &mut typesetter,
        );
        node
    });
    let mut current_root = None;
    let mut drawing = test_drawing(
        &mut typesetter,
        &mut fonts,
        &mut pictures,
        &mut ids,
        &mut edits,
        &style,
    );
    let (base_root, _) = drawing.root(&mut dummy, None);
    let wrapped = drawing.apply_touch_overlay(
        &mut overlay,
        base_root,
        &mut current_root,
        &handles,
        bar_draw(bar_node, bar_layout.as_ref(), None),
        style.accent.background,
    );
    assert_ne!(wrapped, base_root);
    let path_count = drawing
        .edits
        .iter()
        .filter(|e| {
            matches!(
                e,
                Edit::Node {
                    node: NodeData::Path(_),
                    ..
                }
            )
        })
        .count();
    assert_eq!(
        path_count, 2,
        "expected 2 teardrop paths for Start and End handles"
    );

    let restored = drawing.apply_touch_overlay(
        &mut overlay,
        base_root,
        &mut current_root,
        &[],
        None,
        style.accent.background,
    );
    assert_eq!(restored, base_root);
}

pub(crate) type LoupeStubServer = (
    std::os::unix::net::UnixStream,
    std::sync::Arc<std::sync::Mutex<Vec<(f64, f64, f64)>>>,
    std::thread::JoinHandle<()>,
);

fn write_wl_global(
    stream: &mut std::os::unix::net::UnixStream,
    reg: u32,
    name: u32,
    iface: &str,
    ver: u32,
) {
    use std::io::Write;

    let len = iface.len() + 1;
    let padded = (len + 3) & !3;
    let size = 8 + 4 + 4 + padded + 4;
    let mut msg = Vec::with_capacity(size);
    msg.extend_from_slice(&reg.to_ne_bytes());
    msg.extend_from_slice(&(u32::try_from(size).expect("size") << 16).to_ne_bytes());
    msg.extend_from_slice(&name.to_ne_bytes());
    msg.extend_from_slice(&u32::try_from(len).expect("len").to_ne_bytes());
    msg.extend_from_slice(iface.as_bytes());
    msg.resize(msg.len() + (padded - iface.len()), 0);
    msg.extend_from_slice(&ver.to_ne_bytes());
    let _ = stream.write_all(&msg);
}

pub(crate) fn spawn_loupe_stub_server(canvas_version: u32) -> LoupeStubServer {
    use std::io::{Read, Write};
    use std::os::unix::net::UnixStream;
    use std::sync::{Arc, Mutex};

    let (client, mut server) = UnixStream::pair().expect("socket pair");
    let loupes = Arc::new(Mutex::new(Vec::<(f64, f64, f64)>::new()));
    let recorded = Arc::clone(&loupes);
    let thread = std::thread::spawn(move || {
        let mut header = [0_u8; 8];
        let mut payload = Vec::new();
        let (mut reg_id, mut manager_id) = (None, None);
        let mut canvases = Vec::new();
        while server.read_exact(&mut header).is_ok() {
            let object = u32::from_ne_bytes(header[0..4].try_into().expect("obj"));
            let word = u32::from_ne_bytes(header[4..8].try_into().expect("word"));
            let size = (word >> 16) as usize;
            let opcode = word & 0xFFFF;
            if size < 8 {
                break;
            }
            payload.resize(size - 8, 0);
            if server.read_exact(&mut payload).is_err() {
                break;
            }
            if object == 1 && opcode == 1 && payload.len() >= 4 {
                let reg = u32::from_ne_bytes(payload[0..4].try_into().expect("reg"));
                reg_id = Some(reg);
                write_wl_global(&mut server, reg, 1, "wl_compositor", 4);
                write_wl_global(&mut server, reg, 2, "xdg_wm_base", 3);
                write_wl_global(
                    &mut server,
                    reg,
                    3,
                    "meridian_canvas_manager_v1",
                    canvas_version,
                );
                write_wl_global(&mut server, reg, 4, "wl_seat", 5);
            } else if object == 1 && opcode == 0 && payload.len() >= 4 {
                let cb = u32::from_ne_bytes(payload[0..4].try_into().expect("cb"));
                let mut reply = Vec::with_capacity(24);
                reply.extend_from_slice(&cb.to_ne_bytes());
                reply.extend_from_slice(&(12_u32 << 16).to_ne_bytes());
                reply.extend_from_slice(&0_u32.to_ne_bytes());
                reply.extend_from_slice(&1_u32.to_ne_bytes());
                reply.extend_from_slice(&((12_u32 << 16) | 1).to_ne_bytes());
                reply.extend_from_slice(&cb.to_ne_bytes());
                let _ = server.write_all(&reply);
            } else if Some(object) == reg_id && opcode == 0 && payload.len() >= 8 {
                let name = u32::from_ne_bytes(payload[0..4].try_into().expect("name"));
                let tail = payload.len() - 4;
                let new_id = u32::from_ne_bytes(payload[tail..].try_into().expect("id"));
                if name == 3 {
                    manager_id = Some(new_id);
                }
            } else if Some(object) == manager_id && opcode == 1 && payload.len() >= 4 {
                canvases.push(u32::from_ne_bytes(
                    payload[0..4].try_into().expect("canvas"),
                ));
            } else if canvases.contains(&object) && opcode == 8 && payload.len() >= 12 {
                // `meridian_canvas_v1::text_loupe` is opcode 8 with three 24.8 fixed args.
                let fixed = |slice: &[u8]| {
                    f64::from(i32::from_ne_bytes(slice.try_into().expect("fixed"))) / 256.0
                };
                recorded.lock().expect("loupes").push((
                    fixed(&payload[0..4]),
                    fixed(&payload[4..8]),
                    fixed(&payload[8..12]),
                ));
            }
        }
    });
    (client, loupes, thread)
}

#[test]
fn canvas_v13_text_loupe_sends_and_deduplicates_wire_requests() {
    let _loop = meridian_loop::Loop::new().expect("loop");
    let (client, loupes, thread) = spawn_loupe_stub_server(meridian_canvas::WIRE_PROTOCOL_VERSION);
    let display = crate::display::Display::from_socket(client).expect("display");
    let window = WindowSurface::new(&display, &WindowOptions::default(), (0, 0), (0, 0), None);

    // Idle None sends nothing; identical coordinates deduplicate; hide sends once.
    window.set_text_loupe(None);
    window.set_text_loupe(None);
    window.set_text_loupe(Some((42.5, 100.0, 18.0)));
    window.set_text_loupe(Some((42.5, 100.0, 18.0)));
    window.set_text_loupe(None);
    window.set_text_loupe(None);
    display.roundtrip();

    assert_eq!(
        *loupes.lock().expect("loupes"),
        vec![(42.5, 100.0, 18.0), (0.0, 0.0, 0.0)]
    );

    drop(window);
    drop(display);
    thread.join().expect("server");
}

#[test]
fn focus_loss_hides_handles_bar_and_loupe_and_handle_drag_edge_scrolls() {
    let long_text = (0..30)
        .map(|i| format!("word{i}"))
        .collect::<Vec<_>>()
        .join(" ");
    let mut driver = Driver::with_size(440.0, 320.0, |_| EntryApp {
        text: long_text.clone(),
        read_only: false,
        secret: false,
        custom_menu: false,
        top_pad: 80.0,
    });
    let mut t = Instant::now();

    // Double-tap and drag End handle past the right edge to trigger edge auto-scroll.
    double_tap_hold(&mut driver, (45.0, 98.0), &mut t);
    t += Duration::from_millis(20);
    driver.touch_event(&up(), t);
    let end_pt = handle_center(&driver, HandleKind::End);
    t += Duration::from_millis(40);
    driver.touch_event(&down(end_pt.0, end_pt.1), t);
    t += Duration::from_millis(20);
    driver.touch_event(&moved(430.0, end_pt.1), t);
    let _ = driver.tick_at(t);
    t += Duration::from_millis(120);
    let _ = driver.tick_at(t);
    let scrolled_x = match &find_node(driver.primary_root(), &|n| {
        matches!(n.shown, Shown::Entry(_))
    })
    .expect("entry")
    .shown
    {
        Shown::Entry(field) => field.scroll,
        _ => 0.0,
    };
    assert!(
        scrolled_x > 0.0,
        "handle drag past right edge must auto-scroll"
    );
    assert!(driver.text_loupe().is_some());

    // Losing surface focus immediately hides loupe, handles, and floating bar.
    driver.touch_event(&Input::Focused(false), t);
    assert_eq!(driver.text_loupe(), None);
    assert_eq!(driver.touch_handles(), [] as [super::VisibleHandle; 0]);
    assert!(driver.touch_bar().is_none());
}

fn apply_all_edits(tree: &mut meridian_canvas::Tree<()>, edits: &mut Vec<Edit>, stage: &str) {
    let mut effects = Vec::new();
    for edit in edits.drain(..) {
        tree.apply(edit, &mut effects)
            .unwrap_or_else(|err| panic!("{stage}: canvas Tree::apply failed: {err:?}"));
    }
}

struct OverlayTreeHarness {
    typesetter: Typesetter,
    style: Style,
    ids: Ids,
    overlay: TouchOverlay,
    fonts: NoFonts,
    pictures: NoPictures,
    edits: Vec<Edit>,
    current_root: Option<meridian_canvas::NodeId>,
    canvas_tree: meridian_canvas::Tree<()>,
}

impl OverlayTreeHarness {
    fn new() -> Self {
        Self {
            typesetter: Typesetter::default(),
            style: Style::new(meridian_style::Choices::default()),
            ids: Ids::default(),
            overlay: TouchOverlay::default(),
            fonts: NoFonts,
            pictures: NoPictures,
            edits: Vec::new(),
            current_root: None,
            canvas_tree: meridian_canvas::Tree::default(),
        }
    }

    fn draw_frame(
        &mut self,
        stage: &str,
        shows: bool,
        focus: &mut super::Focus,
        root: &mut Node<()>,
    ) {
        focus.mark(root);
        let pre = focus.touch_scroll_signature(root);
        let style = self.style;
        let mut drawing = test_drawing(
            &mut self.typesetter,
            &mut self.fonts,
            &mut self.pictures,
            &mut self.ids,
            &mut self.edits,
            &style,
        );
        let (content_root, _) = drawing.root(root, None);
        focus.refresh_touch_scroll_after_draw(root, pre);
        let next = if shows {
            let bar_node = focus.sync_touch_layout(root, drawing.typesetter, Some(&style));
            let bar = bar_draw(bar_node, focus.touch_bar(), focus.touch_bar_pressed());
            drawing.apply_touch_overlay(
                &mut self.overlay,
                content_root,
                &mut self.current_root,
                focus.touch_handles(),
                bar,
                style.accent.background,
            )
        } else {
            drawing.clear_touch_overlay(&mut self.overlay, &mut self.current_root);
            content_root
        };
        let target_root = shows.then_some(next);
        if self.current_root != target_root {
            self.edits.push(Edit::Root(target_root));
            self.current_root = target_root;
        }
        apply_all_edits(&mut self.canvas_tree, &mut self.edits, stage);
        assert_eq!(
            self.canvas_tree.root(),
            self.current_root,
            "{stage}: root mismatch"
        );
    }
    fn tap_at(
        &mut self,
        focus: &mut super::Focus,
        root: &mut Node<()>,
        at: (f32, f32),
        t: &mut Instant,
        pass_pressed: bool,
    ) {
        let style = self.style;
        let mut told = Vec::new();
        let _ = focus.touch_down(root, F1, at, *t, &mut self.typesetter, Some(&style));
        if pass_pressed {
            focus.pressed(root, at, false, false, *t, &mut self.typesetter);
        }
        *t += Duration::from_millis(30);
        let _ = focus.touch_up(root, F1, *t, &mut self.typesetter, Some(&style), &mut told);
    }
}

#[test]
fn touch_overlay_edits_apply_cleanly_to_canvas_tree_across_lifecycle() {
    let mut harness = OverlayTreeHarness::new();
    let mut focus = super::Focus::default();
    focus.keyboard(true);
    focus.set_touch_viewport(meridian_canvas::Rect {
        x: 0.0,
        y: 0.0,
        width: 440.0,
        height: 320.0,
    });

    let view: View<()> = crate::column![
        empty().min_size(0.0, 80.0),
        entry("alpha beta gamma").min_size(360.0, 36.0),
    ]
    .into();
    let mut root = Node::new(view);
    focus.allocate(
        &mut root,
        Place {
            x: 0.0,
            y: 0.0,
            width: 440.0,
            height: 320.0,
        },
        &mut harness.typesetter,
    );

    harness.draw_frame("idle", true, &mut focus, &mut root);
    let content_root = harness.canvas_tree.root().expect("content root");

    let mut t = Instant::now();
    harness.tap_at(&mut focus, &mut root, (48.0, 98.0), &mut t, true);
    harness.draw_frame("tap-active-caret", true, &mut focus, &mut root);
    assert_eq!(focus.touch_handles().len(), 1);
    assert_ne!(harness.canvas_tree.root(), Some(content_root));

    t += Duration::from_millis(60);
    harness.tap_at(&mut focus, &mut root, (48.0, 98.0), &mut t, false);
    harness.draw_frame("selection-plus-bar", true, &mut focus, &mut root);
    assert_eq!(focus.touch_handles().len(), 2);
    assert!(focus.touch_bar().is_some());

    focus.dismiss_touch();
    harness.draw_frame("dismiss-idle", true, &mut focus, &mut root);
    assert_eq!(harness.canvas_tree.root(), Some(content_root));

    t += Duration::from_millis(500);
    harness.tap_at(&mut focus, &mut root, (48.0, 98.0), &mut t, true);
    harness.draw_frame("tap-again", true, &mut focus, &mut root);
    assert_eq!(focus.touch_handles().len(), 1);
    assert_ne!(harness.canvas_tree.root(), Some(content_root));

    harness.draw_frame("hidden", false, &mut focus, &mut root);
    assert_eq!(harness.canvas_tree.root(), None);
}

struct MultilineEntryApp {
    text: String,
    top_pad: f32,
}

impl Component for MultilineEntryApp {
    type Message = Msg;

    fn update(&mut self, message: Msg) {
        if let Msg::Edited(next) = message {
            self.text = next;
        }
    }

    fn view(&self, _: &AppContext) -> Vec<Surface<Msg>> {
        let field = entry(&self.text)
            .multiline()
            .accessible_name("Notes")
            .on_input(Msg::Edited)
            .min_size(360.0, 120.0);
        let body: View<Msg> = crate::column![empty().min_size(0.0, self.top_pad), field]
            .padding(crate::view::Insets {
                top: 0.0,
                right: 20.0,
                bottom: 0.0,
                left: 20.0,
            })
            .into();
        vec![window(0, WindowOptions::new().size(440, 320), body)]
    }
}

#[test]
fn entry_selection_bar_centers_over_real_selection_bounds() {
    // Case 1: Single-line entry, word selected halfway across the line.
    let mut single = Driver::with_size(440.0, 320.0, |_| EntryApp {
        text: "one two three four middle six seven".into(),
        read_only: false,
        secret: false,
        custom_menu: false,
        top_pad: 80.0,
    });
    let mut t = Instant::now();
    // Double-tap near x=155 (inside "middle", well past x=0).
    double_tap_hold(&mut single, (155.0, 98.0), &mut t);
    t += Duration::from_millis(20);
    single.touch_event(&up(), t);
    let handles = single.touch_handles();
    assert_eq!(handles.len(), 2);
    let expected_center = f32::midpoint(handles[0].anchor.x, handles[1].anchor.x);
    let bar = single.touch_bar().expect("single-line selection bar");
    let bar_center = bar.rect.x + bar.rect.width * 0.5;
    assert!(
        (bar_center - expected_center).abs() <= 2.0,
        "single-line bar center {bar_center} must match selection center {expected_center}"
    );

    // Case 2: Multiline entry, word selected on line 2 (y > 0 inside field)
    // far enough from edges that the floating bar is unclamped horizontally.
    let mut multi = Driver::with_size(440.0, 320.0, |_| MultilineEntryApp {
        text: "first line text\none two three four middle six seven\nthird line text".into(),
        top_pad: 80.0,
    });
    let mut mt = Instant::now();
    // Line 2 sits ~24px below the field top (y = 80 + 24 = 104).
    double_tap_hold(&mut multi, (170.0, 106.0), &mut mt);
    mt += Duration::from_millis(20);
    multi.touch_event(&up(), mt);
    let selected = entry_caret_and_sel(multi.primary_root()).1;
    assert_eq!(selected.as_deref(), Some("middle"));
    let m_handles = multi.touch_handles();
    assert_eq!(m_handles.len(), 2);
    let expected_cx = f32::midpoint(m_handles[0].anchor.x, m_handles[1].anchor.x);
    let expected_top = m_handles[0].anchor.top.min(m_handles[1].anchor.top);
    let m_bar = multi.touch_bar().expect("multiline selection bar");
    let m_bar_cx = m_bar.rect.x + m_bar.rect.width * 0.5;
    assert!(
        (m_bar_cx - expected_cx).abs() <= 2.0,
        "multiline bar center {m_bar_cx} must match line-2 selection center {expected_cx}"
    );
    let gap_above = expected_top - (m_bar.rect.y + m_bar.rect.height);
    assert!(
        (gap_above - 10.0).abs() <= 2.0,
        "multiline bar must sit 10px above line 2 (top={expected_top}), got gap {gap_above}"
    );
}

#[test]
fn caret_reveal_scroll_keeps_handle_visible_across_blink_redraws() {
    let mut harness = OverlayTreeHarness::new();
    let mut focus = super::Focus::default();
    focus.keyboard(true);
    focus.set_touch_viewport(meridian_canvas::Rect {
        x: 0.0,
        y: 0.0,
        width: 240.0,
        height: 200.0,
    });

    let long_text = "word00 word01 word02 word03 word04 word05 word06 word07 word08 word09";
    let mut root = Node::new(
        crate::column![
            empty::<()>().min_size(0.0, 40.0),
            entry(long_text).min_size(140.0, 36.0),
        ]
        .into(),
    );
    focus.allocate(
        &mut root,
        Place {
            x: 0.0,
            y: 0.0,
            width: 240.0,
            height: 200.0,
        },
        &mut harness.typesetter,
    );
    harness.draw_frame("initial", true, &mut focus, &mut root);

    let mut t = Instant::now();
    harness.tap_at(&mut focus, &mut root, (100.0, 58.0), &mut t, true);

    // Move caret to end so `drawing.root`'s `fit_scroll` must scroll horizontally.
    let entry_node =
        find_node_mut(&mut root, &|n| matches!(n.shown, Shown::Entry(_))).expect("entry node");
    if let Shown::Entry(field) = &mut entry_node.shown {
        field.set_selection(long_text.len(), long_text.len());
        assert_eq!(field.scroll, 0.0);
    }

    // Frame 1: `drawing.root` scrolls via `fit_scroll`; handle stays visible.
    harness.draw_frame("fit-scroll", true, &mut focus, &mut root);
    let scrolled_after_draw = match &find_node(&root, &|n| matches!(n.shown, Shown::Entry(_)))
        .expect("entry")
        .shown
    {
        Shown::Entry(field) => field.scroll,
        _ => 0.0,
    };
    assert!(scrolled_after_draw > 0.0);
    assert_eq!(focus.touch_handles().len(), 1);

    // Frame 2 (caret blink redraw): handle stays visible.
    harness.draw_frame("blink-redraw", true, &mut focus, &mut root);
    assert_eq!(focus.touch_handles().len(), 1);

    // Real user scroll outside draw still hides the caret handle.
    let entry_node =
        find_node_mut(&mut root, &|n| matches!(n.shown, Shown::Entry(_))).expect("entry node");
    if let Shown::Entry(field) = &mut entry_node.shown {
        field.scroll = (field.scroll - 20.0).max(0.0);
    }
    harness.draw_frame("user-scroll", true, &mut focus, &mut root);
    assert_eq!(focus.touch_handles(), []);
}

fn find_node_mut<'a, M>(
    node: &'a mut Node<M>,
    pred: &impl Fn(&Node<M>) -> bool,
) -> Option<&'a mut Node<M>> {
    if pred(node) {
        return Some(node);
    }
    node.children
        .iter_mut()
        .find_map(|c| find_node_mut(c, pred))
}

#[test]
fn secondary_click_dismisses_touch_handles_and_caret_bar_select_all_keeps_bar_open() {
    let mut driver = Driver::with_size(440.0, 320.0, |_| EntryApp {
        text: "alpha beta gamma".into(),
        read_only: false,
        secret: false,
        custom_menu: false,
        top_pad: 80.0,
    });
    let mut t = Instant::now();

    // Single tap -> tap caret handle -> tap Select All keeps bar open with Cut & Copy.
    tap(&mut driver, (48.0, 98.0), &mut t);
    let caret_pt = handle_center(&driver, HandleKind::Caret);
    t += Duration::from_millis(500);
    tap(&mut driver, caret_pt, &mut t);
    assert_eq!(
        bar_actions(&driver),
        vec![TextAction::Paste, TextAction::SelectAll]
    );
    tap_bar_action(&mut driver, TextAction::SelectAll, &mut t);
    assert_eq!(
        entry_caret_and_sel(driver.primary_root()).1.as_deref(),
        Some("alpha beta gamma")
    );
    assert_eq!(driver.touch_handles().len(), 2);
    assert_eq!(
        bar_actions(&driver),
        vec![
            TextAction::Cut,
            TextAction::Copy,
            TextAction::Paste,
            TextAction::SelectAll,
        ]
    );

    // Mouse right-click dismisses active touch handles and bar while opening desktop context menu.
    driver.secondary_click_at(80.0, 98.0);
    assert_eq!(driver.touch_handles(), [] as [super::VisibleHandle; 0]);
    assert!(driver.touch_bar().is_none());
    assert!(has_open_popover(driver.primary_root()));
}

fn bar_draw(
    node: Option<Node<()>>,
    layout: Option<&super::TouchBarLayout>,
    pressed: Option<TextAction>,
) -> Option<crate::draw::TouchBarDraw<'_>> {
    node.zip(layout)
        .map(|(node, layout)| crate::draw::TouchBarDraw {
            node,
            layout,
            pressed,
        })
}

fn bar_button_rect(focus: &super::Focus, action: TextAction) -> meridian_canvas::Rect {
    focus
        .touch_bar()
        .expect("touch bar visible")
        .actions
        .iter()
        .find(|item| item.action == action)
        .expect("requested touch bar action")
        .rect
}

fn rect_center(rect: meridian_canvas::Rect) -> (f32, f32) {
    (rect.x + rect.width * 0.5, rect.y + rect.height * 0.5)
}

fn count_filled_rects(tree: &meridian_canvas::Tree) -> usize {
    tree.nodes()
        .filter(|(_, node)| {
            matches!(
                node.data,
                meridian_canvas::NodeData::Rectangle(ref r) if r.color[3] > 0.0
            )
        })
        .count()
}

fn open_entry_touch_bar() -> (OverlayTreeHarness, Node<()>, super::Focus, Instant) {
    let mut harness = OverlayTreeHarness::new();
    let style = harness.style;
    let view: crate::View<()> = crate::column![
        crate::entry("alpha beta gamma")
            .align(crate::Align::Fill, crate::Align::Start)
            .margin(crate::Insets {
                top: 80.0,
                left: 20.0,
                right: 20.0,
                bottom: 0.0,
            })
    ]
    .into();
    let mut root = Node::new(view.styled_in(&style));
    root.allocate_root(
        crate::tree::Place {
            x: 0.0,
            y: 0.0,
            width: 440.0,
            height: 320.0,
        },
        &mut harness.typesetter,
    );
    let mut focus = super::Focus::default();
    focus.set_touch_viewport(meridian_canvas::Rect {
        x: 0.0,
        y: 0.0,
        width: 440.0,
        height: 320.0,
    });
    harness.draw_frame("initial", true, &mut focus, &mut root);
    let mut t = Instant::now();
    harness.tap_at(&mut focus, &mut root, (85.0, 98.0), &mut t, true);
    t += Duration::from_millis(80);
    harness.tap_at(&mut focus, &mut root, (85.0, 98.0), &mut t, false);
    harness.draw_frame("bar_idle", true, &mut focus, &mut root);
    (harness, root, focus, t)
}

#[test]
fn touch_bar_button_press_renders_pressed_fill_and_rim_tap_hits_action() {
    let (mut harness, mut root, mut focus, mut t) = open_entry_touch_bar();
    let style = harness.style;
    let idle_rects = count_filled_rects(&harness.canvas_tree);

    let copy_rect = bar_button_rect(&focus, TextAction::Copy);
    let copy_pt = rect_center(copy_rect);
    t += Duration::from_millis(50);
    assert_eq!(
        focus.touch_down(
            &mut root,
            F1,
            copy_pt,
            t,
            &mut harness.typesetter,
            Some(&style)
        ),
        super::TouchConsume::Consumed
    );
    harness.draw_frame("bar_pressed", true, &mut focus, &mut root);
    assert!(
        count_filled_rects(&harness.canvas_tree) > idle_rects,
        "pressing a touch bar button must draw a pressed highlight rectangle"
    );

    t += Duration::from_millis(20);
    let outside = (copy_rect.x + copy_rect.width * 0.5, copy_rect.y - 40.0);
    assert_eq!(
        focus.touch_moved(&mut root, F1, outside, &mut harness.typesetter),
        super::TouchConsume::Consumed
    );
    harness.draw_frame("bar_slide_off", true, &mut focus, &mut root);
    assert_eq!(
        count_filled_rects(&harness.canvas_tree),
        idle_rects,
        "sliding off the touch bar button must clear its pressed highlight"
    );

    t += Duration::from_millis(20);
    assert_eq!(
        focus.touch_moved(&mut root, F1, copy_pt, &mut harness.typesetter),
        super::TouchConsume::Consumed
    );
    harness.draw_frame("bar_slide_back", true, &mut focus, &mut root);
    assert!(count_filled_rects(&harness.canvas_tree) > idle_rects);
    let _ = focus.touch_moved(&mut root, F1, outside, &mut harness.typesetter);
    let mut told = Vec::new();
    let (consumed, clip) = focus.touch_up(
        &mut root,
        F1,
        t,
        &mut harness.typesetter,
        Some(&style),
        &mut told,
    );
    assert_eq!(consumed, super::TouchConsume::Consumed);
    assert_eq!(clip, None);
    harness.draw_frame("bar_cancelled", true, &mut focus, &mut root);
    assert_eq!(count_filled_rects(&harness.canvas_tree), idle_rects);

    let bar_rect = focus.touch_bar().expect("bar still open").rect;
    let select_rect = bar_button_rect(&focus, TextAction::SelectAll);
    let rim_pt = (select_rect.x + select_rect.width * 0.5, bar_rect.y + 1.0);
    t += Duration::from_millis(50);
    assert_eq!(
        focus.touch_down(
            &mut root,
            F1,
            rim_pt,
            t,
            &mut harness.typesetter,
            Some(&style)
        ),
        super::TouchConsume::Consumed
    );
    harness.draw_frame("rim_pressed", true, &mut focus, &mut root);
    assert!(count_filled_rects(&harness.canvas_tree) > idle_rects);
    t += Duration::from_millis(30);
    let (consumed, _) = focus.touch_up(
        &mut root,
        F1,
        t,
        &mut harness.typesetter,
        Some(&style),
        &mut told,
    );
    assert_eq!(consumed, super::TouchConsume::Consumed);
    harness.draw_frame("select_all_done", true, &mut focus, &mut root);
    assert_eq!(
        entry_caret_and_sel(&root).1.as_deref(),
        Some("alpha beta gamma")
    );
    assert_eq!(count_filled_rects(&harness.canvas_tree), idle_rects);
}
