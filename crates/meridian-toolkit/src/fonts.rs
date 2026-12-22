//! System font family enumeration and a searchable preferences font picker row
//! with live font preview.

use std::{borrow::Cow, rc::Rc};

use meridian_motion::Spring;
use meridian_style::{DIM, Tier};
pub use meridian_text::{Font, FontFamilyInfo, monospace_font_families, system_font_families};

use crate::{
    IntoView, Widget, WidgetAccess, WidgetInput, WidgetLayout, WidgetLook, WidgetMotion,
    access::Role,
    i18n::tr,
    paint,
    rows::{
        MENU_PADDING, MENU_ROW_SIDES, SEARCHED_LIST, SEARCHED_MENU_WIDTH, error_label, fill_line,
        form_line, opening_line, search_entry,
    },
    view::{Align, Axis, Insets, Paint, Side, View, column, empty, icon, label, scroll},
};

const ROW_VALUE_MAX_WIDTH: f32 = 240.0;
const PREVIEW_RADIUS: f32 = 8.0;
const DEFAULT_PREVIEW_PROPORTIONAL: &str = "AaBbCc 0123";
const DEFAULT_PREVIEW_MONOSPACE: &str = "AaBbCc 0O1lI {}[]";

/// A searchable preferences row for choosing a font family, from
/// [`font_picker_row`]: shows the active family rendered in itself, opens a
/// searchable popover listing installed families (optionally restricted to
/// monospace) with a "Use System Default" option and a live preview sample.
#[must_use]
pub struct FontPickerRow<M> {
    line: View<M>,
    title: String,
    subtitle: String,
    selected: Option<String>,
    search: String,
    on_search: Rc<dyn Fn(String) -> M>,
    on_select: Rc<dyn Fn(Option<String>) -> M>,
    families: Option<Vec<FontFamilyInfo>>,
    monospace_only: bool,
    system_default: bool,
    system_default_label: Option<String>,
    preview_text: Option<String>,
    preview_size: Option<f32>,
    closed: Option<M>,
    error: Option<String>,
}

/// A preferences row titled `title` for selecting a font family.
///
/// Pass `selected` as `None` (or `Some("")`) when using the system default
/// font. Typing in the picker's search field emits `on_search`; picking a
/// family emits `on_select(Some(family))` and picking "Use System Default"
/// emits `on_select(None)`.
#[doc(alias = "font")]
#[doc(alias = "font_picker")]
#[track_caller]
pub fn font_picker_row<M: 'static>(
    title: impl Into<String>,
    selected: Option<&str>,
    search: &str,
    on_search: impl Fn(String) -> M + 'static,
    on_select: impl Fn(Option<String>) -> M + 'static,
) -> FontPickerRow<M> {
    let selected = selected
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned);
    FontPickerRow {
        line: opening_line(),
        title: title.into(),
        subtitle: String::new(),
        selected,
        search: search.to_owned(),
        on_search: Rc::new(on_search),
        on_select: Rc::new(on_select),
        families: None,
        monospace_only: false,
        system_default: true,
        system_default_label: None,
        preview_text: None,
        preview_size: None,
        closed: None,
        error: None,
    }
}

impl<M> FontPickerRow<M> {
    /// Sets a subtitle under the row title; none while empty.
    pub fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = subtitle.into();
        self
    }

    /// Restricts choices to fixed-width (monospace) families and uses
    /// [`Font::MONOSPACE`] as the default preview font when `monospace_only`
    /// is true.
    pub fn monospace_only(mut self, monospace_only: bool) -> Self {
        self.monospace_only = monospace_only;
        self
    }

    /// Controls whether the "Use System Default" option is offered at the top
    /// of the picker (default `true`).
    pub fn system_default(mut self, enabled: bool) -> Self {
        self.system_default = enabled;
        self
    }

    /// Overrides the label shown for the system default choice.
    pub fn system_default_label(mut self, label_text: impl Into<String>) -> Self {
        self.system_default_label = Some(label_text.into());
        self
    }

    /// Supplies an explicit list of font families instead of querying
    /// [`system_font_families`] on build (useful when loading families on a
    /// background thread or supplying deterministic fixtures in tests).
    pub fn families(mut self, families: impl IntoIterator<Item = FontFamilyInfo>) -> Self {
        self.families = Some(families.into_iter().collect());
        self
    }

    /// Sets the live preview sample text rendered in the active font inside
    /// the picker popover; pass an empty string to hide the preview strip.
    pub fn preview_text(mut self, text: impl Into<String>) -> Self {
        self.preview_text = Some(text.into());
        self
    }

    /// Sets the point size used for the live preview sample inside the picker
    /// popover when positive and finite.
    pub fn preview_size(mut self, points: f32) -> Self {
        self.preview_size = (points.is_finite() && points > 0.0).then_some(points);
        self
    }

    /// Tells `opened` when the picker popover opens.
    pub fn on_open(mut self, opened: M) -> Self {
        self.line.handlers_mut().press = Some(opened);
        self
    }

    /// Tells `closed` when the picker popover closes.
    pub fn on_close(mut self, closed: M) -> Self {
        self.closed = Some(closed);
        self
    }

    /// Shows an inline validation error under the value while `message` is
    /// non-empty.
    pub fn error(mut self, message: impl Into<String>) -> Self {
        let message = message.into();
        self.error = (!message.is_empty()).then_some(message);
        self
    }
}

impl<M: 'static> From<FontPickerRow<M>> for View<M> {
    fn from(picker: FontPickerRow<M>) -> Self {
        let default_label = picker
            .system_default_label
            .clone()
            .unwrap_or_else(|| tr!("use-system-default"));
        let active_font = font_for(picker.selected.as_deref(), picker.monospace_only, None);
        let shown = picker
            .selected
            .clone()
            .unwrap_or_else(|| default_label.clone());
        let popover = build_popover(&picker, &default_label);

        let FontPickerRow {
            mut line,
            title,
            subtitle,
            closed,
            error,
            ..
        } = picker;

        let value = crate::row![
            label(shown.clone())
                .font(active_font)
                .ellipsize()
                .max_width(ROW_VALUE_MAX_WIDTH)
                .align(Align::End, Align::Center),
            icon("pan-down-symbolic", 16.0).align(Align::Center, Align::Center),
        ]
        .spacing(6.0)
        .align(Align::End, Align::Center);
        let value = View::from(value).owned_popover(Side::Bottom, popover, closed);
        let control: View<M> = match error {
            Some(message) => crate::column![value, error_label(message)]
                .spacing(4.0)
                .align(Align::End, Align::Center)
                .into(),
            None => value,
        };
        let access = line.handlers_mut().access.get_or_insert_with(Box::default);
        access.role.get_or_insert(Role::ComboBox);
        access.name.get_or_insert(title.clone());
        access.description.get_or_insert(subtitle.clone());
        access.shows.get_or_insert(shown);
        fill_line(line, form_line(title, subtitle, control))
    }
}

impl<M: 'static> IntoView<M> for FontPickerRow<M> {}

impl<M: 'static> Widget for FontPickerRow<M> {
    type Message = M;

    fn with_view(self, change: impl FnOnce(View<M>) -> View<M>) -> Self {
        Self {
            line: change(self.line),
            ..self
        }
    }
}

fn font_for(family: Option<&str>, monospace_only: bool, size: Option<f32>) -> Font {
    let base = if monospace_only {
        Font::MONOSPACE
    } else {
        Font::BODY
    };
    let font = match family {
        Some(name) if !name.is_empty() => base.family(name),
        _ => base,
    };
    match size {
        Some(points) => font.size(points),
        None => font,
    }
}

fn filtered_families(catalog: &[FontFamilyInfo], monospace_only: bool, query: &str) -> Vec<String> {
    let wanted = query.trim().to_lowercase();
    catalog
        .iter()
        .filter(|family| !monospace_only || family.monospace)
        .filter(|family| wanted.is_empty() || family.name.to_lowercase().contains(&wanted))
        .map(|family| family.name.clone())
        .collect()
}

enum FirstMatch {
    Default,
    Family(String),
}

fn build_popover<M: 'static>(picker: &FontPickerRow<M>, default_label: &str) -> View<M> {
    let (items, first_match) = build_choice_items(picker, default_label);
    let list_content: View<M> = if items.is_empty() {
        crate::overlay![
            label(tr!("no-results"))
                .opacity(DIM)
                .align(Align::Center, Align::Center)
                .margin(Insets::y(12.0))
        ]
        .into()
    } else {
        column(items).arrow_navigation().role(Role::Menu).into()
    };

    let list = scroll(Axis::Down, list_content).max_content_size(SEARCHED_LIST);
    let on_search = Rc::clone(&picker.on_search);
    let mut filter = search_entry(&picker.search, tr!("search-font-name"), move |text| {
        on_search(text)
    })
    .on_glass()
    .autofocus()
    .key("search");
    if let Some(first) = first_match {
        let choice = match first {
            FirstMatch::Default => None,
            FirstMatch::Family(name) => Some(name),
        };
        filter = filter.on_submit((picker.on_select)(choice));
    }

    let preview = preview_strip(picker);
    let body = crate::column![filter, list.key("list"), ..preview]
        .spacing(MENU_PADDING)
        .margin(Insets::all(MENU_PADDING));
    View::from(
        crate::overlay![body]
            .min_size(SEARCHED_MENU_WIDTH, 0.0)
            .clip(),
    )
    .styled(|look, style| {
        crate::view::widget::material::app_part(look, style, Tier::Menu, style.floating);
        crate::menu::card_corners(look, style);
    })
}

fn build_choice_items<M: 'static>(
    picker: &FontPickerRow<M>,
    default_label: &str,
) -> (Vec<View<M>>, Option<FirstMatch>) {
    let catalog: Cow<'_, [FontFamilyInfo]> = match picker.families.as_deref() {
        Some(explicit) => Cow::Borrowed(explicit),
        None => Cow::Owned(system_font_families()),
    };
    let wanted = picker.search.trim().to_lowercase();
    let show_default = picker.system_default
        && (wanted.is_empty() || default_label.to_lowercase().contains(&wanted));
    let matching = filtered_families(&catalog, picker.monospace_only, &picker.search);

    let mut items: Vec<View<M>> = Vec::with_capacity(matching.len() + usize::from(show_default));
    let mut first_match: Option<FirstMatch> = None;

    if show_default {
        first_match = Some(FirstMatch::Default);
        let default_font = font_for(None, picker.monospace_only, None);
        items.push(
            font_choice_row(
                default_label.to_owned(),
                default_font,
                picker.selected.is_none(),
                (picker.on_select)(None),
            )
            .key("font-default"),
        );
    }

    for family_name in matching {
        first_match.get_or_insert_with(|| FirstMatch::Family(family_name.clone()));
        let is_selected = picker
            .selected
            .as_deref()
            .is_some_and(|chosen| chosen.eq_ignore_ascii_case(&family_name));
        let face_font = Font::BODY.family(&family_name);
        let key_name = family_name.clone();
        items.push(
            font_choice_row(
                family_name.clone(),
                face_font,
                is_selected,
                (picker.on_select)(Some(family_name)),
            )
            .key(("font", key_name)),
        );
    }

    (items, first_match)
}

fn font_choice_row<M: 'static>(name: String, font: Font, selected: bool, pick: M) -> View<M> {
    let parts = crate::row![
        label(name.clone())
            .font(font)
            .ellipsize()
            .align(Align::Start, Align::Center)
            .expand_width(),
        icon("object-select-symbolic", 16.0)
            .opacity(if selected { 1.0 } else { 0.0 })
            .align(Align::Center, Align::Center),
    ]
    .spacing(8.0)
    .margin(Insets {
        top: 0.0,
        right: MENU_ROW_SIDES,
        bottom: 0.0,
        left: MENU_ROW_SIDES,
    });
    View::from(crate::overlay![parts].min_size(0.0, crate::menu::item_height()))
        .styled(crate::menu::item_corners)
        .hover_background(paint::ROW_HOVER)
        .pressed_background(paint::LIST_ROW_PRESSED)
        .color_transition(Spring::QUICK)
        .on_press(pick)
        .accessible_name(name)
        .role(Role::MenuItemRadio)
        .toggled(selected)
}

fn preview_strip<M>(picker: &FontPickerRow<M>) -> Option<View<M>> {
    let sample = match picker.preview_text.as_deref() {
        Some("") => return None,
        Some(custom) => custom,
        None if picker.monospace_only => DEFAULT_PREVIEW_MONOSPACE,
        None => DEFAULT_PREVIEW_PROPORTIONAL,
    };
    let preview_font = font_for(
        picker.selected.as_deref(),
        picker.monospace_only,
        picker.preview_size,
    );
    let separator = empty()
        .min_size(0.0, 1.0)
        .background(paint::LIST_SEPARATOR)
        .hidden_from_access();
    let sample_box = crate::overlay![
        label(sample.to_owned())
            .font(preview_font)
            .ellipsize()
            .align(Align::Start, Align::Center)
            .margin(Insets::xy(10.0, 8.0))
    ]
    .radius(PREVIEW_RADIUS)
    .background(Paint::Foreground(0.04))
    .key("font-preview");
    Some(
        crate::column![separator, sample_box]
            .spacing(MENU_PADDING)
            .into(),
    )
}

#[cfg(test)]
mod tests {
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
}
