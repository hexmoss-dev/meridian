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
