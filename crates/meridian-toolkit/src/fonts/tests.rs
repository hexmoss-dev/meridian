use super::{
    DEFAULT_PREVIEW_MONOSPACE, FontFamilyInfo, filtered_families, font_picker_row,
    monospace_font_families, system_font_families,
};
use crate::{
    Context, WidgetLayout, card_list,
    surface::{Component, LayerOptions, Surface, layer},
    testing::Driver,
};

fn sample_catalog() -> Vec<FontFamilyInfo> {
    vec![
        FontFamilyInfo {
            name: "DejaVu Sans Mono".to_owned(),
            monospace: true,
        },
        FontFamilyInfo {
            name: "Inter".to_owned(),
            monospace: false,
        },
        FontFamilyInfo {
            name: "JetBrains Mono".to_owned(),
            monospace: true,
        },
        FontFamilyInfo {
            name: "Manrope".to_owned(),
            monospace: false,
        },
    ]
}

#[test]
fn filtered_families_respects_monospace_and_case_insensitive_search() {
    let catalog = sample_catalog();
    assert_eq!(
        filtered_families(&catalog, true, ""),
        vec!["DejaVu Sans Mono", "JetBrains Mono"]
    );
    assert_eq!(filtered_families(&catalog, false, "man"), vec!["Manrope"]);
    assert_eq!(
        filtered_families(&catalog, true, "JET"),
        vec!["JetBrains Mono"]
    );
    assert_eq!(filtered_families(&catalog, true, "Inter"), [""; 0]);
}

#[test]
fn reexported_system_font_enumeration_matches_meridian_text() {
    assert_eq!(
        system_font_families(),
        meridian_text::system_font_families()
    );
    assert_eq!(
        monospace_font_families(),
        meridian_text::monospace_font_families()
    );
}

#[derive(Clone, Debug)]
enum PickerMsg {
    Search(String),
    Select(Option<String>),
}

struct FontPrefs {
    selected: Option<String>,
    search: String,
    monospace_only: bool,
    preview_text: Option<String>,
    catalog: Vec<FontFamilyInfo>,
}

impl Component for FontPrefs {
    type Message = PickerMsg;

    fn update(&mut self, msg: PickerMsg) {
        match msg {
            PickerMsg::Search(text) => self.search = text,
            PickerMsg::Select(family) => {
                self.selected = family;
                self.search.clear();
            }
        }
    }

    fn view(&self, _: &Context) -> Vec<Surface<PickerMsg>> {
        let mut picker = font_picker_row(
            "Editor Font",
            self.selected.as_deref(),
            &self.search,
            PickerMsg::Search,
            PickerMsg::Select,
        )
        .subtitle("Used in the code view")
        .monospace_only(self.monospace_only)
        .families(self.catalog.clone())
        .preview_size(12.0);
        if let Some(sample) = &self.preview_text {
            picker = picker.preview_text(sample.clone());
        }
        let view = card_list([picker]).min_size(420.0, 0.0);
        vec![layer("prefs", LayerOptions::default(), view)]
    }
}

#[test]
fn driver_filters_picks_family_and_resets_to_system_default() {
    let mut driver = Driver::new(|_| FontPrefs {
        selected: None,
        search: String::new(),
        monospace_only: true,
        preview_text: None,
        catalog: sample_catalog(),
    });

    assert_eq!(
        driver.value_of("Editor Font").as_deref(),
        Some("Use System Default")
    );

    // Open the picker popover: monospace-only hides proportional families and shows preview.
    driver.press("Editor Font");
    assert!(driver.shows("Use System Default"));
    assert!(driver.shows("DejaVu Sans Mono"));
    assert!(driver.shows("JetBrains Mono"));
    assert!(!driver.shows("Inter"));
    assert!(driver.shows(DEFAULT_PREVIEW_MONOSPACE));

    // Search filters the family list case-insensitively.
    driver.type_into("Search fonts", "jet");
    assert!(driver.shows("JetBrains Mono"));
    assert!(!driver.shows("DejaVu Sans Mono"));

    // Selecting a family updates state and the row's displayed value.
    driver.press("JetBrains Mono");
    assert_eq!(
        driver.with(|state| state.selected.clone()),
        Some("JetBrains Mono".to_owned())
    );
    assert_eq!(
        driver.value_of("Editor Font").as_deref(),
        Some("JetBrains Mono")
    );

    // Re-opening and selecting "Use System Default" clears the custom family.
    driver.press("Editor Font");
    driver.press("Use System Default");
    assert_eq!(driver.with(|state| state.selected.clone()), None);
    assert_eq!(
        driver.value_of("Editor Font").as_deref(),
        Some("Use System Default")
    );

    // Unmatched search shows empty-results text instead of an empty blank menu.
    driver.press("Editor Font");
    driver.type_into("Search fonts", "no-such-font-xyz");
    assert!(driver.shows("No Results"));
}

#[test]
fn driver_shows_all_families_and_custom_preview_when_not_monospace_only() {
    let mut driver = Driver::new(|_| FontPrefs {
        selected: Some("Inter".to_owned()),
        search: String::new(),
        monospace_only: false,
        preview_text: Some("The quick brown fox".to_owned()),
        catalog: sample_catalog(),
    });

    assert_eq!(driver.value_of("Editor Font").as_deref(), Some("Inter"));
    driver.press("Editor Font");
    assert!(driver.shows("Inter"));
    assert!(driver.shows("Manrope"));
    assert!(driver.shows("JetBrains Mono"));
    assert!(driver.shows("The quick brown fox"));
}

#[test]
fn font_picker_popover_search_entry_avoids_nested_app_glass() {
    use meridian_style::{Choices, Style};

    fn keyed<M>(
        node: &crate::tree::Node<M>,
        target: crate::view::Key,
    ) -> Option<&crate::tree::Node<M>> {
        if node.key == Some(target) {
            return Some(node);
        }
        node.children.iter().find_map(|child| keyed(child, target))
    }

    let app_on = Style::new(Choices {
        app: true,
        glass: true,
        glass_apps: true,
        shadows: true,
        ..Choices::default()
    });
    let picker = font_picker_row(
        "Editor Font",
        None,
        "",
        PickerMsg::Search,
        PickerMsg::Select,
    )
    .families(sample_catalog());
    let popup = super::build_popover(&picker, "Use System Default");
    let root = crate::draw::drawn_in_style(popup, &app_on, 320.0, 400.0);
    assert!(
        root.look.glass.is_some(),
        "font picker menu card uses glass"
    );
    let search = keyed(&root, crate::view::Key::of("search")).expect("popover search entry");
    assert!(
        search.look.glass.is_none() && search.look.box_shadow.is_none(),
        "font picker search entry inside glass popover must not nest glass or drop shadow"
    );
}

#[test]
fn font_picker_clear_keeps_popover_open_and_clears_search() {
    let mut driver = Driver::new(|_| FontPrefs {
        selected: None,
        search: String::new(),
        monospace_only: true,
        preview_text: None,
        catalog: sample_catalog(),
    });

    driver.press("Editor Font");
    driver.type_into("Search fonts", "jet");
    assert!(driver.shows("JetBrains Mono"));
    assert!(!driver.shows("DejaVu Sans Mono"));

    driver.press("Clear");
    assert_eq!(driver.with(|state| state.search.clone()), "");
    assert!(
        driver.shows("DejaVu Sans Mono"),
        "clicking Clear inside FontPickerRow must keep the popover open"
    );

    let picker = font_picker_row(
        "Editor Font",
        None,
        "jet",
        PickerMsg::Search,
        PickerMsg::Select,
    )
    .families(sample_catalog());
    let popup = super::build_popover(&picker, "Use System Default");
    let mut root = crate::draw::drawn(popup, 320.0, 400.0);
    let clear_pt = crate::input::keyed_center(
        &root,
        crate::input::Frame::SURFACE,
        crate::view::Key::of("clear"),
    )
    .expect("font picker clear center");
    let mut focus = crate::focus::Focus::default();
    let mut fingers = crate::input::Fingers::default();
    let mut typesetter = meridian_text::Typesetter::default();
    focus.keyboard(true);
    focus.mark(&mut root);
    let before = focus.focused();
    let now = std::time::Instant::now();
    let mut told = Vec::new();
    let mut lifts = Vec::new();
    focus.pressed(&mut root, clear_pt, true, false, now, &mut typesetter);
    let _ = fingers.take(
        &mut root,
        &crate::seat::Input::Down {
            by: crate::Finger::Pointer,
            x: clear_pt.0,
            y: clear_pt.1,
            keys: crate::Modifiers::default(),
        },
        now,
        now,
        &mut told,
        &mut lifts,
    );
    focus.let_go();
    let _ = fingers.take(
        &mut root,
        &crate::seat::Input::Up {
            by: crate::Finger::Pointer,
        },
        now,
        now,
        &mut told,
        &mut lifts,
    );
    focus.tell(&mut root, &mut told);
    assert!(
        !fingers.pressed.picked,
        "pointer Clear inside FontPickerRow popover must not dismiss the popover"
    );
    assert_eq!(focus.focused(), before);
}
