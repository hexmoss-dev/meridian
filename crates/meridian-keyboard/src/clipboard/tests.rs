use std::{cell::RefCell, rc::Rc};

use meridian_locale::tr;
use meridian_toolkit::{
    Align, Context, Placed, View, WidgetLayout, empty, label, overlay,
    surface::{Component, Surface, WindowOptions, window},
    testing::Driver,
};

use super::*;
use crate::keys::Message;

struct PageHarness {
    page: ClipboardPage,
    row_height: f32,
    pasted: Vec<String>,
    cleared: usize,
    first_placed: Rc<RefCell<Option<Placed>>>,
    last_placed: Rc<RefCell<Option<Placed>>>,
}

impl Component for PageHarness {
    type Message = Message;

    fn update(&mut self, message: Message) {
        match message {
            Message::Paste(text) => self.pasted.push(text),
            Message::ClearClipboard => {
                self.cleared += 1;
                self.page.entries.clear();
            }
            _ => {}
        }
    }

    fn view(&self, _: &Context) -> Vec<Surface<Message>> {
        let first_slot = Rc::clone(&self.first_placed);
        let last_slot = Rc::clone(&self.last_placed);
        let first: View<Message> = overlay![label("ABC").align(Align::Center, Align::Center)]
            .on_placed(move |placed| {
                first_slot.replace(Some(placed));
                Message::ClipboardChanged
            })
            .into();
        let last: View<Message> = overlay![empty()]
            .on_placed(move |placed| {
                last_slot.replace(Some(placed));
                Message::ClipboardChanged
            })
            .into();
        let content = self.page.view(self.row_height, first, last);
        vec![window("clipboard", WindowOptions::default(), content)]
    }
}

fn harness_with(width: f32, height: f32, entries: Vec<String>) -> Driver<PageHarness> {
    Driver::with_size(width, height, move |sender| {
        let mut page = ClipboardPage::new(sender);
        page.entries = entries;
        PageHarness {
            page,
            row_height: 48.0,
            pasted: Vec::new(),
            cleared: 0,
            first_placed: Rc::default(),
            last_placed: Rc::default(),
        }
    })
}

#[test]
fn preview_text_collapses_blank_lines_tabs_and_truncates_cleanly() {
    assert_eq!(preview_text("   \n\t\n  "), "");
    assert_eq!(
        preview_text("  first\t\tline  \r\n\r\n\n   second   line  \n third "),
        "first line\nsecond line\nthird"
    );

    let long = "a".repeat(SHOWN_CHARS + 50);
    let shown = preview_text(&long);
    assert_eq!(shown.chars().count(), SHOWN_CHARS + 1);
    assert!(shown.ends_with('…'));
}

#[test]
fn clear_button_disabled_when_empty_and_clears_when_populated() {
    let mut empty_driver = harness_with(580.0, 192.0, Vec::new());
    assert!(empty_driver.shows(&tr!("nothing-copied-yet")));
    empty_driver.shortcut("Tab");
    assert_ne!(
        empty_driver.focused().as_deref(),
        Some(tr!("clear-all").as_str())
    );

    let original = "Line 1\n\nLine 2 with   spaces";
    let mut filled = harness_with(580.0, 192.0, vec![original.to_owned(), "second".to_owned()]);
    filled.press(&preview_text(original));
    assert_eq!(filled.with(|h| h.pasted.clone()), vec![original]);

    filled.press(&tr!("clear-all"));
    assert_eq!(filled.with(|h| h.cleared), 1);
    assert!(filled.shows(&tr!("nothing-copied-yet")));
}

#[test]
fn bottom_bar_buttons_stay_compact_in_wide_and_narrow_layouts() {
    let entries = vec![
        "x".repeat(280),
        "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n11\n12".to_owned(),
    ];

    for (width, height) in [
        (384.0, 192.0),
        (480.0, 192.0),
        (580.0, 192.0),
        (1900.0, 240.0),
    ] {
        let driver = harness_with(width, height, entries.clone());
        let first = driver
            .with(|h| *h.first_placed.borrow())
            .expect("first bar key placed");
        let last = driver
            .with(|h| *h.last_placed.borrow())
            .expect("last bar key placed");
        assert!(
            first.width <= 120.0,
            "first key stretched to {} at width {width}",
            first.width
        );
        assert!(
            last.width <= 120.0,
            "last key stretched to {} at width {width}",
            last.width
        );
        assert!(
            last.x + last.width <= width + 1.0,
            "bottom bar overflowed width {width}: last ends at {}",
            last.x + last.width
        );
    }
}

#[test]
fn entry_heights_stay_compact_and_width_clamped_on_wide_plates() {
    struct EntryBoundsHarness {
        entries: Vec<String>,
        placed: Rc<RefCell<Vec<Option<Placed>>>>,
    }

    impl Component for EntryBoundsHarness {
        type Message = Message;

        fn update(&mut self, _: Message) {}

        fn view(&self, _: &Context) -> Vec<Surface<Message>> {
            let rows = self.entries.iter().enumerate().map(|(index, text)| {
                let slot = Rc::clone(&self.placed);
                entry_view(index, text).on_placed(move |rect| {
                    slot.borrow_mut()[index] = Some(rect);
                    Message::ClipboardChanged
                })
            });
            let list = column(rows).clamp(ENTRY_MAX_WIDTH, ENTRY_MAX_WIDTH);
            let view: View<Message> = scroll(Axis::Down, list).expand().into();
            vec![window("entries", WindowOptions::default(), view)]
        }
    }

    let entries = vec![
        "Short".to_owned(),
        "Line 1\n\nLine 2\nLine 3\nLine 4\nLine 5\nLine 6\nLine 7\nLine 8".to_owned(),
        "word ".repeat(60),
    ];
    let count = entries.len();
    let driver = Driver::with_size(1900.0, 240.0, move |_| EntryBoundsHarness {
        entries,
        placed: Rc::new(RefCell::new(vec![None; count])),
    });
    let rects: Vec<Placed> = driver
        .with(|h| h.placed.borrow().clone())
        .into_iter()
        .map(|slot| slot.expect("entry placed"))
        .collect();
    assert_eq!(rects.len(), 3);
    for (idx, rect) in rects.iter().enumerate() {
        assert!(
            rect.width <= ENTRY_MAX_WIDTH + 1.0,
            "entry {idx} widened to {} (expected <= {ENTRY_MAX_WIDTH})",
            rect.width
        );
        assert!(
            rect.height <= 64.0,
            "entry {idx} grew too tall: {}",
            rect.height
        );
    }
}
