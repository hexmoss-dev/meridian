//! Window rules: where and how the windows of an app open, which meridian
//! follows from `window-rules` as each window opens. A rule can take the
//! app of a window open, which meridian lists on its control socket.

use meridian_locale::{tr, tr_noop};
use std::rc::Rc;

use meridian_config::groups;
use meridian_toolkit::{
    Align, Insets, Sender, Side, Steps, View, Widget, WidgetAccess, WidgetInput, WidgetLayout,
    WidgetLook, card_list, column, combo_row, entry, entry_row, expander_row, form_dialog, label,
    list_row, overlay, paint, popover_card, section, sections, spin_row, style::DIM, switch_row,
};
use serde::Deserialize;

use crate::{
    applets::flat_button,
    config,
    rows::row_button,
    window::{Message as Shown, Page, Ui},
};

const DIALOG_WIDTH: f32 = 460.0;
/// How wide the list of windows to pick from is, and how tall at most.
const PICKS_WIDTH: f32 = 320.0;
const PICKS_HEIGHT: f32 = 360.0;
const PICKS: &str = "rule-picks";

#[derive(Debug, Clone, PartialEq)]
struct Rule {
    app_id: String,
    title: String,
    tag: String,
    workspace: u32,
    size: Option<(i32, i32)>,
    position: Option<(i32, i32)>,
    maximized: bool,
    above: bool,
    sticky: bool,
    opacity: u32,
    titlebar: Option<bool>,
    shadow: Option<bool>,
    hidden_from_captures: bool,
    refresh_cap: Option<u32>,
}

impl Default for Rule {
    fn default() -> Self {
        Self {
            app_id: String::new(),
            title: String::new(),
            tag: String::new(),
            workspace: 0,
            size: None,
            position: None,
            maximized: false,
            above: false,
            sticky: false,
            opacity: 100,
            titlebar: None,
            shadow: None,
            hidden_from_captures: false,
            refresh_cap: None,
        }
    }
}

impl Rule {
    fn from_kept(kept: &groups::WindowRule) -> Self {
        let pair = |first: Option<i32>, second: Option<i32>| Some((first?, second?));
        let opacity = (kept.opacity.unwrap_or(1.0) * 100.0)
            .round()
            .clamp(0.0, 100.0) as u32;
        Self {
            app_id: kept.app_id.clone(),
            title: kept.title.clone(),
            tag: kept.tag.clone(),
            workspace: kept.workspace.unwrap_or(0),
            size: pair(kept.width, kept.height),
            position: pair(kept.x, kept.y),
            maximized: kept.maximized,
            above: kept.above,
            sticky: kept.sticky,
            opacity,
            titlebar: kept.titlebar,
            shadow: kept.shadow,
            hidden_from_captures: kept.hidden_from_captures,
            refresh_cap: kept.refresh_cap.filter(|&hz| hz > 0),
        }
    }

    fn to_kept(&self) -> groups::WindowRule {
        groups::WindowRule {
            app_id: self.app_id.clone(),
            title: self.title.clone(),
            tag: self.tag.clone(),
            workspace: (self.workspace > 0).then_some(self.workspace),
            width: self.size.map(|(width, _)| width),
            height: self.size.map(|(_, height)| height),
            x: self.position.map(|(x, _)| x),
            y: self.position.map(|(_, y)| y),
            maximized: self.maximized,
            above: self.above,
            sticky: self.sticky,
            opacity: (self.opacity < 100).then(|| f64::from(self.opacity) / 100.0),
            titlebar: self.titlebar,
            shadow: self.shadow,
            hidden_from_captures: self.hidden_from_captures,
            refresh_cap: self.refresh_cap.filter(|&hz| hz > 0),
        }
    }

    fn title(&self) -> String {
        if self.app_id.is_empty() {
            tr!("any-app")
        } else {
            self.app_id.clone()
        }
    }

    fn describe(&self) -> String {
        let mut parts = Vec::new();
        if !self.title.is_empty() {
            parts.push(tr!("titled-title", title = &self.title));
        }
        if !self.tag.is_empty() {
            parts.push(tr!("tagged-tag", tag = &self.tag));
        }
        if self.workspace > 0 {
            parts.push(tr!(
                "workspace-number",
                number = &self.workspace.to_string()
            ));
        }
        if let Some((width, height)) = self.size {
            parts.push(format!("{width} × {height}"));
        }
        if let Some((x, y)) = self.position {
            parts.push(tr!("at-x-y", x = &x.to_string(), y = &y.to_string()));
        }
        for (on, what) in [
            (self.maximized, tr_noop!("maximized")),
            (self.above, tr_noop!("always-on-top")),
            (self.sticky, tr_noop!("on-every-workspace")),
        ] {
            if on {
                parts.push(tr!(what));
            }
        }
        if self.opacity < 100 {
            parts.push(tr!("percent-opaque", percent = &self.opacity.to_string()));
        }
        match self.titlebar {
            Some(true) => parts.push(tr!("with-a-titlebar")),
            Some(false) => parts.push(tr!("without-a-titlebar")),
            None => {}
        }
        match self.shadow {
            Some(true) => parts.push(tr!("with-shadow-and-corners")),
            Some(false) => parts.push(tr!("without-shadow-and-corners")),
            None => {}
        }
        if self.hidden_from_captures {
            parts.push(tr!("hidden-from-screen-captures"));
        }
        if let Some(hz) = self.refresh_cap {
            parts.push(tr!("max-refresh-hz", hz = &hz.to_string()));
        }
        parts.join(" · ")
    }
}

/// A field of the rule typed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    AppId,
    Title,
    Tag,
}

/// A number of the rule set by a spin row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Number {
    Workspace,
    Width,
    Height,
    X,
    Y,
    Opacity,
}

/// A switch of the rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flag {
    Size,
    Position,
    Maximized,
    Above,
    Sticky,
    Hidden,
}

#[derive(Clone)]
pub enum Message {
    Edit(Option<usize>),
    Typed(Field, String),
    Set(Number, f64),
    Flip(Flag),
    Titlebar(Option<bool>),
    Shadow(Option<bool>),
    RefreshCap(Option<u32>),
    SeamlessRates(Rc<[u32]>),
    Pick,
    Windows(Rc<[OpenWindow]>),
    Picked(OpenWindow),
    Save,
    Remove(usize),
    Cancel,
}

struct Form {
    editing: Option<usize>,
    rule: Rule,
    saved_refresh_cap: Option<u32>,
    size: (i32, i32),
    position: (i32, i32),
    windows: Option<Rc<[OpenWindow]>>,
}

struct Rules {
    sender: Sender<Shown>,
    seamless_rates: Rc<[u32]>,
    form: Option<Form>,
}

pub fn page(sender: &Sender<Shown>) -> Box<dyn Page> {
    let rules = Rules {
        sender: sender.clone(),
        seamless_rates: Rc::from([]),
        form: None,
    };
    rules.query_seamless_rates();
    Box::new(rules)
}

fn rules() -> Vec<Rule> {
    (config::get::<groups::WindowRules>().rules)
        .iter()
        .map(Rule::from_kept)
        .collect()
}

fn set_rules(rules: &[Rule]) {
    let rules: Vec<_> = rules.iter().map(Rule::to_kept).collect();
    config::change(move |kept: &mut groups::WindowRules| kept.rules = rules);
}

fn can_save(rule: &Rule) -> bool {
    [&rule.app_id, &rule.title, &rule.tag]
        .iter()
        .any(|text| !text.trim().is_empty())
}

impl Rules {
    fn query_seamless_rates(&self) {
        let sender = self.sender.clone();
        meridian_loop::spawn(async move {
            let rates = match seamless_rates().await {
                Ok(rates) => rates,
                Err(error) => {
                    tracing::debug!("cannot read seamless refresh modes: {error}");
                    Vec::new()
                }
            };
            sender.send(Shown::WindowRules(Message::SeamlessRates(rates.into())));
        });
    }

    fn start_editing(&mut self, index: Option<usize>) {
        self.query_seamless_rates();
        let all = rules();
        let editing = index.filter(|&index| index < all.len());
        let rule = editing
            .and_then(|index| all.get(index).cloned())
            .unwrap_or_default();
        self.form = Some(Form {
            editing,
            saved_refresh_cap: rule.refresh_cap,
            size: rule.size.unwrap_or((800, 600)),
            position: rule.position.unwrap_or((0, 0)),
            rule,
            windows: None,
        });
    }

    fn remove_rule(index: usize) {
        let mut kept = rules();
        if index < kept.len() {
            kept.remove(index);
            set_rules(&kept);
        }
    }

    fn apply_number(form: &mut Form, number: Number, value: f64) {
        let value = value.round() as i32;
        let rule = &mut form.rule;
        match number {
            Number::Workspace => rule.workspace = value.max(0) as u32,
            Number::Width => form.size.0 = value,
            Number::Height => form.size.1 = value,
            Number::X => form.position.0 = value,
            Number::Y => form.position.1 = value,
            Number::Opacity => rule.opacity = value.max(0) as u32,
        }
        if rule.size.is_some() {
            rule.size = Some(form.size);
        }
        if rule.position.is_some() {
            rule.position = Some(form.position);
        }
    }

    fn apply_flag(form: &mut Form, flag: Flag) {
        let rule = &mut form.rule;
        match flag {
            Flag::Size => rule.size = rule.size.xor(Some(form.size)),
            Flag::Position => rule.position = rule.position.xor(Some(form.position)),
            Flag::Maximized => rule.maximized = !rule.maximized,
            Flag::Above => rule.above = !rule.above,
            Flag::Sticky => rule.sticky = !rule.sticky,
            Flag::Hidden => rule.hidden_from_captures = !rule.hidden_from_captures,
        }
    }

    fn pick_windows(&mut self) {
        if let Some(form) = &mut self.form {
            form.windows = None;
        }
        let sender = self.sender.clone();
        meridian_loop::spawn(async move {
            let mut windows = match open_windows().await {
                Ok(windows) => windows,
                Err(error) => {
                    tracing::warn!("no windows to pick from: {error}");
                    Vec::new()
                }
            };
            windows.sort_by_key(|window| window.title.to_lowercase());
            sender.send(Shown::WindowRules(Message::Windows(windows.into())));
        });
    }

    fn save_form(&mut self) {
        if self.form.as_ref().is_some_and(|form| can_save(&form.rule))
            && let Some(form) = self.form.take()
        {
            let mut rule = form.rule;
            for text in [&mut rule.app_id, &mut rule.title, &mut rule.tag] {
                *text = text.trim().to_owned();
            }
            let mut all = rules();
            match form.editing.and_then(|index| all.get_mut(index)) {
                Some(kept) => *kept = rule,
                None => all.push(rule),
            }
            set_rules(&all);
        }
    }
}

impl Page for Rules {
    fn showing(&mut self, shown: bool) {
        if shown {
            self.query_seamless_rates();
        }
    }

    fn update(&mut self, _: &Ui, message: &Shown) {
        let message = match message {
            Shown::WindowRules(message) => message,
            Shown::Escape if self.form.is_some() => &Message::Cancel,
            _ => return,
        };
        match message {
            &Message::Edit(index) => {
                self.start_editing(index);
                return;
            }
            &Message::Remove(index) => {
                Self::remove_rule(index);
                return;
            }
            Message::SeamlessRates(rates) => {
                self.seamless_rates = Rc::clone(rates);
                return;
            }
            Message::Pick => {
                if self.form.is_some() {
                    self.pick_windows();
                }
                return;
            }
            Message::Save => {
                self.save_form();
                return;
            }
            Message::Cancel => {
                self.form = None;
                return;
            }
            _ => {}
        }
        let Some(form) = &mut self.form else {
            return;
        };
        match message {
            Message::Typed(field, text) => match field {
                Field::AppId => form.rule.app_id.clone_from(text),
                Field::Title => form.rule.title.clone_from(text),
                Field::Tag => form.rule.tag.clone_from(text),
            },
            &Message::Set(number, value) => Self::apply_number(form, number, value),
            &Message::Flip(flag) => Self::apply_flag(form, flag),
            Message::Titlebar(titlebar) => form.rule.titlebar = *titlebar,
            Message::Shadow(shadow) => form.rule.shadow = *shadow,
            Message::RefreshCap(cap) => form.rule.refresh_cap = *cap,
            Message::Windows(windows) => form.windows = Some(Rc::clone(windows)),
            Message::Picked(window) => {
                if window.app_id.is_empty() {
                    form.rule.title.clone_from(&window.title);
                } else {
                    form.rule.app_id.clone_from(&window.app_id);
                }
            }
            Message::Edit(_)
            | Message::Remove(_)
            | Message::SeamlessRates(_)
            | Message::Pick
            | Message::Save
            | Message::Cancel => {}
        }
    }

    fn view(&self, _: &Ui) -> View<Shown> {
        let rows: Vec<View<Shown>> = rules()
            .into_iter()
            .enumerate()
            .map(|(index, rule)| {
                list_row(rule.title())
                    .subtitle(rule.describe())
                    .suffix(row_button(
                        "user-trash-symbolic",
                        &tr!("remove"),
                        Shown::WindowRules(Message::Remove(index)),
                    ))
                    .on_press(Shown::WindowRules(Message::Edit(Some(index))))
                    .key(index)
            })
            .map(Into::into)
            .collect();
        let add = flat_button(
            Some("list-add-symbolic"),
            None,
            &tr!("add-rule"),
            Shown::WindowRules(Message::Edit(None)),
        )
        .key("add");
        sections([section(tr!("window-rules"))
            .description(tr!("where-and-how-the-windows-of"))
            .suffix(add)
            .contents((!rows.is_empty()).then(|| card_list(rows)))
            .key("rules")])
        .into()
    }

    fn dialog(&self, ui: &Ui) -> Option<View<Shown>> {
        let form = self.form.as_ref()?;
        let rule = &form.rule;
        let groups = vec![
            rule_match_section(ui, form),
            rule_opens_section(ui, form),
            rule_kept_section(rule, &self.seamless_rates, form.saved_refresh_cap),
            rule_privacy_section(rule),
        ];
        let (title, confirm) = if form.editing.is_some() {
            (tr!("edit-rule"), tr!("save"))
        } else {
            (tr!("add-rule"), tr!("add"))
        };
        Some(
            form_dialog(
                title,
                sections(groups)
                    .scrolled()
                    .max_content_size(ui.dialog_room()),
            )
            .width(DIALOG_WIDTH)
            .cancel(tr!("cancel"), Shown::WindowRules(Message::Cancel))
            .confirm(
                confirm,
                can_save(rule).then_some(Shown::WindowRules(Message::Save)),
            )
            .into(),
        )
    }
}

fn rule_field(field: Field, title: String, text: &str, suffix: Option<View<Shown>>) -> View<Shown> {
    let typed = entry(text)
        .on_input(move |text| Shown::WindowRules(Message::Typed(field, text)))
        .on_submit(Shown::WindowRules(Message::Save))
        .align(Align::Fill, Align::Center);
    let typed = if field == Field::AppId {
        typed.focus_on_show()
    } else {
        typed
    };
    entry_row(title, typed)
        .suffixes(suffix)
        .key(format!("{field:?}"))
        .into()
}

fn rule_number(
    number: Number,
    title: String,
    subtitle: String,
    value: i32,
    steps: Steps,
) -> View<Shown> {
    View::from(
        spin_row(title, f64::from(value), steps, move |value| {
            Shown::WindowRules(Message::Set(number, value))
        })
        .subtitle(subtitle)
        .key(format!("{number:?}")),
    )
}

fn rule_flag(flag: Flag, title: String, subtitle: String, on: bool) -> View<Shown> {
    switch_row(title, on, Shown::WindowRules(Message::Flip(flag)))
        .subtitle(subtitle)
        .key(format!("{flag:?}"))
        .into()
}

fn rule_pair(
    ui: &Ui,
    flag: Flag,
    title: String,
    subtitle: String,
    on: bool,
    rows: [View<Shown>; 2],
) -> View<Shown> {
    let id = format!("rule:{flag:?}");
    let expanded = ui.is_expanded(&id);
    let enable = if on {
        Shown::WindowRules(Message::Flip(flag))
    } else {
        Shown::Both(Rc::from([
            Shown::WindowRules(Message::Flip(flag)),
            Shown::Expand(id.clone(), true),
        ]))
    };
    expander_row(title, rows)
        .on_expand(expanded, Shown::Expand(id.clone(), !expanded))
        .subtitle(subtitle)
        .enable_switch(on, enable)
        .key(id)
        .into()
}

fn rule_match_section(ui: &Ui, form: &Form) -> View<Shown> {
    let mut pick = flat_button(
        Some("view-list-bullet-symbolic"),
        None,
        &tr!("take-the-app-id-of-an"),
        Shown::Both(Rc::from([
            Shown::Open(PICKS.to_owned()),
            Shown::WindowRules(Message::Pick),
        ])),
    );
    if ui.is_open(PICKS) {
        pick = pick
            .popover(Side::Bottom, picks(form.windows.as_deref()))
            .on_popover_dismissed(Shown::Dismiss);
    }
    section("")
        .description(tr!("windows-matching-all-three-leave-one"))
        .rows([
            rule_field(
                Field::AppId,
                tr!("app-id"),
                &form.rule.app_id,
                Some(pick.key("pick")),
            ),
            rule_field(Field::Title, tr!("title-contains"), &form.rule.title, None),
            rule_field(Field::Tag, tr!("tag"), &form.rule.tag, None),
        ])
        .key("match")
        .into()
}

fn rule_opens_section(ui: &Ui, form: &Form) -> View<Shown> {
    let rule = &form.rule;
    let large = Steps::new(1.0, 16384.0, 10.0);
    let along = Steps::new(0.0, 16384.0, 10.0);
    section(tr!("opens"))
        .rows([
            rule_number(
                Number::Workspace,
                tr!("on-workspace"),
                tr!("n-0-for-the-one-shown"),
                i32::try_from(rule.workspace).unwrap_or(0),
                Steps::new(0.0, 36.0, 1.0),
            ),
            rule_pair(
                ui,
                Flag::Size,
                tr!("size"),
                tr!("in-pixels"),
                rule.size.is_some(),
                [
                    rule_number(
                        Number::Width,
                        tr!("width"),
                        String::new(),
                        form.size.0,
                        large,
                    ),
                    rule_number(
                        Number::Height,
                        tr!("height"),
                        String::new(),
                        form.size.1,
                        large,
                    ),
                ],
            ),
            rule_pair(
                ui,
                Flag::Position,
                tr!("position"),
                tr!("from-the-top-left-of-the"),
                rule.position.is_some(),
                [
                    rule_number(
                        Number::X,
                        tr!("across"),
                        String::new(),
                        form.position.0,
                        along,
                    ),
                    rule_number(
                        Number::Y,
                        tr!("down"),
                        String::new(),
                        form.position.1,
                        along,
                    ),
                ],
            ),
        ])
        .key("opens")
        .into()
}

fn rule_kept_section(
    rule: &Rule,
    seamless_rates: &[u32],
    saved_refresh_cap: Option<u32>,
) -> View<Shown> {
    let mut rows = vec![
        rule_flag(
            Flag::Maximized,
            tr!("maximized"),
            String::new(),
            rule.maximized,
        ),
        rule_flag(Flag::Above, tr!("always-on-top"), String::new(), rule.above),
        rule_flag(
            Flag::Sticky,
            tr!("on-every-workspace"),
            String::new(),
            rule.sticky,
        ),
        rule_number(
            Number::Opacity,
            tr!("opacity"),
            tr!("percent-2"),
            i32::try_from(rule.opacity).unwrap_or(100),
            Steps::new(10.0, 100.0, 5.0),
        ),
        either(
            "rule:titlebar",
            tr!("titlebar"),
            tr!("always-or-never-the-desktop-draws"),
            tr!("as-the-app-asks"),
            rule.titlebar,
            Message::Titlebar,
        ),
        either(
            "rule:shadow",
            tr!("shadow-and-corners"),
            tr!("always-or-never-the-desktop-rounds"),
            tr!("as-the-window-looks"),
            rule.shadow,
            Message::Shadow,
        ),
    ];
    if let Some(row) = refresh_cap_row(rule.refresh_cap, seamless_rates, saved_refresh_cap) {
        rows.push(row);
    }
    section(tr!("kept")).rows(rows).key("kept").into()
}

fn rule_privacy_section(rule: &Rule) -> View<Shown> {
    section(tr!("privacy"))
        .rows([rule_flag(
            Flag::Hidden,
            tr!("hidden-from-screen-captures"),
            tr!("black-in-screenshots-recordings-and-screen"),
            rule.hidden_from_captures,
        )])
        .key("privacy")
        .into()
}

fn refresh_cap_choices(
    seamless_rates: &[u32],
    current: Option<u32>,
    saved: Option<u32>,
) -> Option<Vec<Option<u32>>> {
    let mut rates: Vec<u32> = seamless_rates
        .iter()
        .copied()
        .chain(current)
        .chain(saved)
        .filter(|&hz| hz > 0)
        .collect();
    rates.sort_unstable();
    rates.dedup();
    if rates.is_empty() {
        return None;
    }
    let mut values = Vec::with_capacity(1 + rates.len());
    values.push(None);
    values.extend(rates.into_iter().map(Some));
    Some(values)
}

fn refresh_cap_row(
    value: Option<u32>,
    seamless_rates: &[u32],
    saved: Option<u32>,
) -> Option<View<Shown>> {
    let values = refresh_cap_choices(seamless_rates, value, saved)?;
    let labels: Vec<String> = values
        .iter()
        .map(|cap| match cap {
            None => tr!("default"),
            Some(hz) => tr!("hertz-hz", hertz = &hz.to_string()),
        })
        .collect();
    let at = values.iter().position(|kept| *kept == value).unwrap_or(0);
    Some(
        combo_row(tr!("refresh-rate-cap"), &labels, at, move |at| {
            Shown::WindowRules(Message::RefreshCap(values[at]))
        })
        .subtitle(tr!("caps-display-refresh-seamlessly-while-active"))
        .key("rule:refresh-cap")
        .into(),
    )
}

fn either(
    id: &str,
    title: String,
    subtitle: String,
    left: String,
    value: Option<bool>,
    chosen: fn(Option<bool>) -> Message,
) -> View<Shown> {
    let values = [None, Some(true), Some(false)];
    let at = values.iter().position(|kept| *kept == value).unwrap_or(0);
    combo_row(title, &[left, tr!("always"), tr!("never")], at, move |at| {
        Shown::WindowRules(chosen(values[at]))
    })
    .subtitle(subtitle)
    .key(id.to_owned())
    .into()
}

fn picks(windows: Option<&[OpenWindow]>) -> View<Shown> {
    let list: View<Shown> = match windows {
        None => overlay![meridian_toolkit::spinner().align(Align::Center, Align::Center)]
            .min_size(0.0, 48.0)
            .into(),
        Some([]) => label(tr!("no-windows"))
            .opacity(DIM)
            .align(Align::Center, Align::Center)
            .margin(Insets {
                top: 12.0,
                bottom: 12.0,
                ..Insets::default()
            })
            .into(),
        Some(windows) => {
            let metrics = meridian_toolkit::density_metrics();
            let row_height = metrics.row_height + 6.0;
            let row_radius = metrics.small_button_radius;
            column(windows.iter().map(|window| {
                let title = if window.title.is_empty() {
                    window.app_id.clone()
                } else {
                    window.title.clone()
                };
                let subtitle = if window.tag.is_empty() {
                    window.app_id.clone()
                } else {
                    tr!("app-tagged-tag", app = &window.app_id, tag = &window.tag)
                };
                overlay![
                    column![
                        label(title.clone())
                            .ellipsize()
                            .align(Align::Start, Align::Center),
                        label(subtitle.clone())
                            .font(meridian_toolkit::Font::SMALL)
                            .opacity(DIM)
                            .ellipsize()
                            .align(Align::Start, Align::Center),
                    ]
                    .align(Align::Fill, Align::Center)
                    .margin(Insets {
                        left: 12.0,
                        right: 12.0,
                        ..Insets::default()
                    })
                ]
                .min_size(0.0, row_height)
                .radius(row_radius)
                .accessible_name(title)
                .accessible_description(subtitle)
                .hover_background(paint::ROW_HOVER)
                .pressed_background(paint::LIST_ROW_PRESSED)
                .on_press(Shown::Both(Rc::from([
                    Shown::Dismiss,
                    Shown::WindowRules(Message::Picked(window.clone())),
                ])))
            }))
            .arrow_navigation()
            .into()
        }
    };
    popover_card(
        meridian_toolkit::scroll(meridian_toolkit::Axis::Down, list)
            .max_content_size(PICKS_HEIGHT)
            .min_size(PICKS_WIDTH, 0.0),
    )
}

/// A window as meridian lists it.
#[derive(Debug, Clone, Deserialize)]
pub struct OpenWindow {
    app_id: String,
    title: String,
    #[serde(default)]
    tag: String,
}

#[derive(Debug, Deserialize)]
struct Listed {
    #[serde(default)]
    windows: Vec<OpenWindow>,
}

async fn open_windows() -> Result<Vec<OpenWindow>, meridian_control::AskError> {
    meridian_control::ask_json::<Listed>(&["window"])
        .await
        .map(|listed| listed.windows)
}

#[derive(Debug, Deserialize)]
struct ListedOutputs {
    #[serde(default)]
    outputs: Vec<ListedOutput>,
}

#[derive(Debug, Deserialize)]
struct ListedOutput {
    #[serde(default)]
    seamless_modes: Vec<i32>,
}

fn millihertz_to_hz(millihertz: i32) -> Option<u32> {
    if millihertz <= 0 {
        return None;
    }
    let rounded = (u64::from(millihertz.cast_unsigned()) + 500) / 1000;
    u32::try_from(rounded).ok().filter(|&hz| hz > 0)
}

fn seamless_rates_of(outputs: &[ListedOutput]) -> Vec<u32> {
    let mut rates: Vec<u32> = outputs
        .iter()
        .flat_map(|output| output.seamless_modes.iter().copied())
        .filter_map(millihertz_to_hz)
        .collect();
    rates.sort_unstable();
    rates.dedup();
    rates
}

async fn seamless_rates() -> Result<Vec<u32>, meridian_control::AskError> {
    meridian_control::ask_json::<ListedOutputs>(&["output"])
        .await
        .map(|listed| seamless_rates_of(&listed.outputs))
}

#[cfg(test)]
mod tests {
    use meridian_toolkit::{App, Body, Context, Page as ToolkitPage, testing::AppDriver};

    use super::*;

    struct RulesHarness {
        page: Rules,
        ui: Ui,
    }

    impl App for RulesHarness {
        type Message = Shown;

        fn update(&mut self, message: Self::Message) {
            self.page.update(&self.ui, &message);
        }

        fn body(&self, _cx: &Context) -> Body<Self::Message> {
            Body::page(ToolkitPage::new(meridian_toolkit::empty())).over(self.page.dialog(&self.ui))
        }
    }

    fn harness_with_rule(rule: Rule, seamless_rates: &[u32]) -> AppDriver<RulesHarness> {
        let rates: Rc<[u32]> = seamless_rates.into();
        AppDriver::with_size(800.0, 1200.0, move |sender| RulesHarness {
            page: Rules {
                sender,
                seamless_rates: rates,
                form: Some(Form {
                    editing: Some(0),
                    saved_refresh_cap: rule.refresh_cap,
                    size: rule.size.unwrap_or((800, 600)),
                    position: rule.position.unwrap_or((0, 0)),
                    rule,
                    windows: None,
                }),
            },
            ui: Ui::default(),
        })
    }

    #[test]
    fn a_rule_is_kept_as_it_is_written() {
        let rule = Rule {
            app_id: "org.example.Chat".to_owned(),
            workspace: 2,
            size: Some((800, 600)),
            above: true,
            opacity: 80,
            titlebar: Some(false),
            refresh_cap: Some(60),
            ..Rule::default()
        };
        assert_eq!(Rule::from_kept(&rule.to_kept()), rule);
        assert_eq!(
            rule.describe(),
            "Workspace 2 · 800 × 600 · Always on Top · 80% Opaque · Without a Titlebar · Max 60 Hz"
        );
        assert_eq!(Rule::default().title(), "Any App");
    }

    #[test]
    fn seamless_rates_round_and_merge_across_connected_outputs() {
        let outputs = [
            ListedOutput {
                seamless_modes: vec![59_940, 47_952, 0, -1, 200],
            },
            ListedOutput {
                seamless_modes: vec![119_880, 60_000, 29_970],
            },
            ListedOutput {
                seamless_modes: Vec::new(),
            },
        ];
        assert_eq!(seamless_rates_of(&outputs), [30, 48, 60, 120]);
        assert_eq!(seamless_rates_of(&[]), [] as [u32; 0]);
    }

    #[test]
    fn refresh_cap_row_hides_without_seamless_displays_unless_rule_has_saved_cap() {
        let unsupported = harness_with_rule(
            Rule {
                app_id: "org.example.Chat".to_owned(),
                ..Rule::default()
            },
            &[],
        );
        assert!(!unsupported.shows("Refresh Rate Cap"));

        let mut preserved = harness_with_rule(
            Rule {
                app_id: "org.example.Chat".to_owned(),
                refresh_cap: Some(75),
                ..Rule::default()
            },
            &[],
        );
        assert!(preserved.shows("Refresh Rate Cap"));
        assert_eq!(
            preserved.value_of("Refresh Rate Cap").as_deref(),
            Some("75 Hz")
        );

        preserved.send(Shown::WindowRules(Message::RefreshCap(None)));
        assert!(preserved.shows("Refresh Rate Cap"));
        assert_eq!(
            preserved.value_of("Refresh Rate Cap").as_deref(),
            Some("Default")
        );
    }

    #[test]
    fn refresh_cap_row_lists_only_supported_seamless_rates_and_preserves_saved_value() {
        let mut supported = harness_with_rule(
            Rule {
                app_id: "org.example.Game".to_owned(),
                ..Rule::default()
            },
            &[],
        );
        assert!(!supported.shows("Refresh Rate Cap"));

        supported.send(Shown::WindowRules(Message::SeamlessRates(Rc::from([
            48, 60,
        ]))));
        assert!(supported.shows("Refresh Rate Cap"));
        assert_eq!(
            supported.value_of("Refresh Rate Cap").as_deref(),
            Some("Default")
        );

        supported.press("Refresh Rate Cap");
        assert!(supported.shows("48 Hz"));
        assert!(supported.shows("60 Hz"));
        assert!(!supported.shows("30 Hz"));
        assert!(!supported.shows("50 Hz"));
        assert!(!supported.shows("90 Hz"));
        supported.press("60 Hz");
        assert_eq!(
            supported.with(|h| h.page.form.as_ref().expect("form").rule.refresh_cap),
            Some(60)
        );

        let mut with_saved = harness_with_rule(
            Rule {
                app_id: "org.example.Game".to_owned(),
                refresh_cap: Some(40),
                ..Rule::default()
            },
            &[60],
        );
        assert_eq!(
            with_saved.value_of("Refresh Rate Cap").as_deref(),
            Some("40 Hz")
        );
        with_saved.press("Refresh Rate Cap");
        assert!(with_saved.shows("40 Hz"));
        assert!(with_saved.shows("60 Hz"));
        assert!(!with_saved.shows("30 Hz"));
    }
}
