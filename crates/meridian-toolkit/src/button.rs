//! Buttons: words or a symbol on a control, in the sizes and kinds every
//! app and part of the desktop shares.

use meridian_motion::Spring;
use meridian_style::Style;
use meridian_text::Font;

use crate::{
    IntoView, WidgetAccess, WidgetLayout, WidgetLook, WidgetMotion, controls,
    view::{Align, Insets, Look, View, Widget, icon, label},
};

#[cfg(all(feature = "testing", feature = "own-drawing"))]
pub(crate) const REGULAR: f32 = meridian_style::Density::Default.metrics().regular_button;
#[cfg(any(test, all(feature = "testing", feature = "own-drawing")))]
pub(crate) const REGULAR_RADIUS: f32 = meridian_style::Density::Default
    .metrics()
    .regular_button_radius;
#[cfg(all(feature = "testing", feature = "own-drawing"))]
pub(crate) const LARGE: f32 = meridian_style::Density::Default.metrics().large_button;
#[cfg(all(feature = "testing", feature = "own-drawing"))]
pub(crate) const LARGE_RADIUS: f32 = meridian_style::Density::Default
    .metrics()
    .large_button_radius;
pub(crate) const SMALL: f32 = meridian_style::Density::Default.metrics().small_button;
#[cfg(any(test, all(feature = "testing", feature = "own-drawing")))]
pub(crate) const SMALL_RADIUS: f32 = meridian_style::Density::Default
    .metrics()
    .small_button_radius;
pub(crate) const SIDES: f32 = 10.0;
pub(crate) const SYMBOL: f32 = 16.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Plain,
    Flat,
    Suggested,
    Destructive,
}

/// A button, from [`button`] or [`icon_button`]: plain, at the regular
/// size and with continuous squircle corners until told otherwise.
#[must_use]
pub struct Button<M> {
    view: View<M>,
    kind: Kind,
    active: bool,
    on_glass: bool,
    on_toolbar: bool,
    large: bool,
    small: bool,
    square: bool,
    text: Option<String>,
    icon_name: Option<String>,
    ellipsize: bool,
}

const ICON_GAP: f32 = 6.0;

/// A button showing `text`.
#[track_caller]
pub fn button<M>(text: impl Into<String>) -> Button<M> {
    let text = text.into();
    let content = labelled_content(&text, None, true);
    Button::made(crate::overlay![content].into(), false, Some(text), None)
}

/// A button showing the symbolic icon `name`, called `called` by
/// assistive technologies and in its tooltip.
#[track_caller]
pub fn icon_button<M>(name: impl Into<String>, called: impl Into<String>) -> Button<M> {
    let name = name.into();
    let called = called.into();
    let symbol = icon(&name, SYMBOL).align(Align::Center, Align::Center);
    Button::made(crate::overlay![symbol].into(), true, None, Some(name))
        .accessible_name(called.clone())
        .tooltip(called)
}

fn labelled_content<M>(text: &str, icon_name: Option<&str>, ellipsize: bool) -> View<M> {
    let words = label(text.to_owned())
        .font(Font::HEADING)
        .align(Align::Center, Align::Center);
    let words = if ellipsize { words.ellipsize() } else { words };
    let sides = Insets {
        right: SIDES,
        left: SIDES,
        ..Insets::default()
    };
    match icon_name {
        Some(name) => crate::row![
            icon(name, SYMBOL).align(Align::Center, Align::Center),
            words,
        ]
        .spacing(ICON_GAP)
        .align(Align::Center, Align::Center)
        .margin(sides)
        .into(),
        None => words.margin(sides).into(),
    }
}

impl<M> Button<M> {
    fn made(view: View<M>, square: bool, text: Option<String>, icon_name: Option<String>) -> Self {
        let view = view.styled(|_, _| {}).color_transition(Spring::QUICK);
        let view = if square { view.press_scale() } else { view };
        Self {
            // Its material first, for every look said of it later to win.
            view,
            kind: Kind::Plain,
            active: false,
            on_glass: false,
            on_toolbar: false,
            large: false,
            small: false,
            square,
            text,
            icon_name,
            ellipsize: true,
        }
        .shaped()
        .restyled()
    }

    /// Shows the symbolic icon `name` before the button's label (or replaces
    /// the symbol on an [`icon_button`]).
    pub fn icon(mut self, name: impl Into<String>) -> Self {
        self.icon_name = Some(name.into());
        self.rebuild_content();
        self.shaped()
    }

    fn rebuild_content(&mut self) {
        let inner: View<M> = match (&self.text, &self.icon_name) {
            (Some(text), icon_name) => labelled_content(text, icon_name.as_deref(), self.ellipsize),
            (None, Some(name)) => icon(name, SYMBOL)
                .align(Align::Center, Align::Center)
                .into(),
            (None, None) => return,
        };
        if let crate::view::Kind::Overlay(children) = &mut self.view.kind {
            if let Some(first) = children.first_mut() {
                *first = inner;
            } else {
                children.push(inner);
            }
        }
    }

    /// Filled only under the pointer and pressed, as one among others in a
    /// bar or beside a field.
    pub fn flat(self) -> Self {
        Self {
            kind: Kind::Flat,
            ..self
        }
        .restyled()
    }

    /// The one most asked for, in the accent.
    pub fn suggested(self) -> Self {
        Self {
            kind: Kind::Suggested,
            ..self
        }
        .restyled()
    }

    /// One that loses something, in the destructive red.
    pub fn destructive(self) -> Self {
        Self {
            kind: Kind::Destructive,
            ..self
        }
        .restyled()
    }

    /// Toggled-on state for toggle buttons, styled with a soft accent fill and
    /// accent ink when `active` is true, and reporting its toggled state to
    /// assistive technologies. Distinct from [`Button::suggested`], which uses
    /// a solid accent fill for a primary action.
    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self.toggled(active).restyled()
    }

    /// Set into the glass of the part it is on.
    pub fn on_glass(self) -> Self {
        Self {
            on_glass: true,
            ..self
        }
        .restyled()
    }

    /// As large as a dialog's answers and a page's main action.
    pub fn large(self) -> Self {
        Self {
            large: true,
            small: false,
            ..self
        }
        .shaped()
    }

    /// As small as those on a window's toolbar, beside the window's own
    /// small buttons.
    pub fn small(self) -> Self {
        Self {
            small: true,
            large: false,
            ..self
        }
        .shaped()
    }

    /// As one on a toolbar: small, flat unless it is suggested or
    /// destructive, concentric with its capsule, and keeping its full label
    /// width so overflow moves it into the window menu before its text clips.
    pub fn on_toolbar(mut self) -> Self {
        if self.text.is_some() {
            self.ellipsize = false;
            self.rebuild_content();
        }
        self.on_toolbar = true;
        let button = if self.kind == Kind::Plain {
            self.flat()
        } else {
            self.restyled()
        };
        button.small().radius_within(
            crate::navigation::capsule_radius(),
            crate::navigation::CAPSULE_ROOM,
        )
    }

    fn shaped(self) -> Self {
        let metrics = crate::density::density_metrics();
        let (height, radius) = if self.large {
            (metrics.large_button, metrics.large_button_radius)
        } else if self.small {
            (metrics.small_button, metrics.small_button_radius)
        } else {
            (metrics.regular_button, metrics.regular_button_radius)
        };
        let square = self.square;
        let width = if square { height } else { 0.0 };
        let shaped = self.min_size(width, height).radius(radius);
        // A symbol's stays as wide as it is tall where it is given more room.
        if square {
            shaped.align(Align::Center, Align::Center)
        } else {
            shaped
        }
    }

    fn restyled(mut self) -> Self {
        let (kind, on_glass, on_toolbar, active) =
            (self.kind, self.on_glass, self.on_toolbar, self.active);
        let lifted_app_glass = !on_glass && !on_toolbar;
        self.view.styling[0] = Box::new(move |_, look: &mut Look, style: &Style| {
            if active && matches!(kind, Kind::Plain | Kind::Flat) {
                if lifted_app_glass && kind == Kind::Plain && style.app_glass() {
                    controls::app_glass_active_toggle(look, style);
                } else {
                    controls::active(look, style, on_glass);
                }
                return;
            }
            match kind {
                Kind::Plain if lifted_app_glass && style.app_glass() => {
                    controls::app_glass_interactive(look, style);
                }
                Kind::Plain => controls::control(look, style, on_glass),
                Kind::Flat => controls::flat(look, style),
                Kind::Suggested if lifted_app_glass && style.app_glass() => {
                    controls::app_glass_toned(look, style.app_glass_suggested());
                }
                Kind::Suggested => controls::suggested(look, style, on_glass),
                Kind::Destructive if lifted_app_glass && style.app_glass() => {
                    controls::app_glass_toned(look, style.app_glass_destructive());
                }
                Kind::Destructive => controls::destructive(look, style, on_glass),
            }
        });
        self
    }
}

impl<M> IntoView<M> for Button<M> {}

impl<M> From<Button<M>> for View<M> {
    fn from(button: Button<M>) -> Self {
        button.view
    }
}

impl<M> Widget for Button<M> {
    type Message = M;

    fn with_view(self, change: impl FnOnce(View<M>) -> View<M>) -> Self {
        Self {
            view: change(self.view),
            ..self
        }
    }
}

#[cfg(test)]
#[expect(
    clippy::allow_attributes,
    reason = "float_cmp in tests differs across clippy versions"
)]
#[allow(clippy::float_cmp, reason = "sizes are compared as they were given")]
mod tests {
    use meridian_style::{Choices, Style};

    use super::{Button, button, icon_button};
    use crate::view::{Fill, Paint, View, WidgetLook};

    fn style() -> Style {
        Style::new(Choices::default())
    }

    fn fill(button: Button<()>) -> Option<Fill> {
        View::from(button).styled_in(&style()).look.fill
    }

    #[test]
    fn each_kind_of_button_is_filled_as_the_style_says() {
        let style = style();
        assert_eq!(
            fill(button("Save").suggested()),
            Some(style.accent.button.into())
        );
        assert_eq!(
            fill(button("Delete").destructive()),
            Some(style.destructive.button.into())
        );
        assert_eq!(fill(button("Back").flat()), None);
        assert_eq!(
            fill(button("Cancel")),
            Some(Paint::Foreground(style.controls(false).fill).into())
        );
    }

    #[test]
    fn a_suggested_or_destructive_button_changes_under_the_pointer_and_pressed() {
        for made in [
            button::<()>("Save").suggested(),
            button("Delete").destructive(),
        ] {
            let look = View::from(made).styled_in(&style()).look;
            let (fill, hovered, pressed) = (look.fill, look.hovered, look.pressed);
            assert!(hovered.is_some() && hovered != fill, "{hovered:?}");
            assert!(pressed.is_some() && pressed != fill && pressed != hovered);
        }
    }

    #[test]
    fn active_button_uses_soft_accent_fill_accent_ink_and_toggled_access_state() {
        let style = style();
        let on = View::from(
            icon_button::<()>("media-playlist-shuffle-symbolic", "Shuffle")
                .flat()
                .active(true),
        )
        .styled_in(&style);
        assert_eq!(on.look.fill, Some(style.accent.soft.into()));
        assert_eq!(on.look.foreground, Some(style.accent.color.into()));
        assert_ne!(on.look.fill, Some(style.accent.button.into()));
        assert!(on.look.hovered.is_some() && on.look.hovered != on.look.fill);
        assert!(
            on.look.pressed.is_some()
                && on.look.pressed != on.look.fill
                && on.look.pressed != on.look.hovered
        );
        assert_eq!(
            on.handlers
                .get()
                .and_then(|h| h.access.as_deref())
                .and_then(|a| a.toggled),
            Some(accesskit::Toggled::True)
        );

        let off = View::from(
            icon_button::<()>("media-playlist-shuffle-symbolic", "Shuffle")
                .flat()
                .active(false),
        )
        .styled_in(&style);
        assert_eq!(off.look.fill, None);
        assert_eq!(
            off.handlers
                .get()
                .and_then(|h| h.access.as_deref())
                .and_then(|a| a.toggled),
            Some(accesskit::Toggled::False)
        );

        let toolbar_on = View::from(
            icon_button::<()>("edit-find-symbolic", "Filter")
                .active(true)
                .on_toolbar(),
        )
        .styled_in(&style);
        assert_eq!(toolbar_on.look.fill, Some(style.accent.soft.into()));
        assert_eq!(toolbar_on.look.foreground, Some(style.accent.color.into()));

        let toolbar_off = View::from(
            icon_button::<()>("edit-find-symbolic", "Filter")
                .active(false)
                .on_toolbar(),
        )
        .styled_in(&style);
        assert_eq!(toolbar_off.look.fill, None);
    }

    #[test]
    fn a_toolbar_flattens_a_plain_button_and_keeps_a_suggested_one_filled() {
        let style = style();
        assert_eq!(fill(button("Cancel").on_toolbar()), None);
        let save = View::from(button::<()>("Save").suggested().on_toolbar());
        assert_eq!(save.layout.least[1], 28.0);
        assert_eq!(
            save.styled_in(&style).look.fill,
            Some(style.accent.button.into())
        );
    }

    #[test]
    fn a_fill_said_of_a_button_wins_over_its_kind_told_before_or_after() {
        let red = [1.0, 0.0, 0.0, 1.0];
        assert_eq!(
            fill(button("Go").background(red).suggested()),
            Some(red.into())
        );
        assert_eq!(
            fill(button("Go").suggested().background(red)),
            Some(red.into())
        );
    }

    #[test]
    fn a_button_uses_squircle_corners_at_every_size() {
        let small = View::from(button::<()>("Find").small());
        assert_eq!(small.layout.least[1], 28.0);
        assert_eq!(small.look.radii, [7.0; 4]);
        let large = View::from(button::<()>("Call").large());
        assert_eq!(large.layout.least[1], 44.0);
        assert_eq!(large.look.radii, [12.0; 4]);
        let symbol = View::from(icon_button::<()>("edit-symbolic", "Edit"));
        assert_eq!(symbol.layout.least, [34.0, 34.0]);
        assert_eq!(symbol.look.radii, [9.0; 4]);
    }

    #[test]
    fn icon_adds_a_leading_symbol_and_toolbar_buttons_keep_full_label_width() {
        let mut typesetter = meridian_text::Typesetter::default();
        let plain = View::from(button::<()>("Save Changes"));
        let with_icon = View::from(button::<()>("Save Changes").icon("document-save-symbolic"));
        let on_bar = View::from(button::<()>("Save Changes").on_toolbar());

        let mut plain_node = crate::tree::Node::new(plain);
        let mut icon_node = crate::tree::Node::new(with_icon);
        let mut bar_node = crate::tree::Node::new(on_bar);

        let (plain_min, plain_nat) =
            plain_node.measure(crate::view::Axis::Across, None, &mut typesetter);
        let (_, icon_nat) = icon_node.measure(crate::view::Axis::Across, None, &mut typesetter);
        let (bar_min, bar_nat) = bar_node.measure(crate::view::Axis::Across, None, &mut typesetter);

        assert!(plain_min < plain_nat, "plain button may ellipsize");
        assert!(
            icon_nat > plain_nat + 16.0,
            "icon+label button widens for its symbol: {icon_nat} vs {plain_nat}"
        );
        assert_eq!(
            bar_min, bar_nat,
            "toolbar text button keeps full width so it overflows instead of clipping"
        );
    }

    #[test]
    fn buttons_and_toolbar_capsules_scale_proportionally_across_density_tiers() {
        assert_eq!(crate::density(), meridian_style::Density::Default);

        for tier in meridian_style::Density::ALL {
            let expected = tier.metrics();
            let style = meridian_style::Style::new(meridian_style::Choices {
                density: tier,
                ..meridian_style::Choices::default()
            });
            crate::density::with_density(tier, || {
                assert_eq!(crate::density(), tier);

                let regular = View::from(button::<()>("Save"));
                assert_eq!(regular.layout.least[1], expected.regular_button);
                assert_eq!(regular.look.radii, [expected.regular_button_radius; 4]);

                let small = View::from(button::<()>("Find").small());
                assert_eq!(small.layout.least[1], expected.small_button);
                assert_eq!(small.look.radii, [expected.small_button_radius; 4]);

                let large = View::from(button::<()>("Continue").large());
                assert_eq!(large.layout.least[1], expected.large_button);
                assert_eq!(large.look.radii, [expected.large_button_radius; 4]);

                let toolbar_from_large = View::from(button::<()>("Save").large().on_toolbar());
                assert_eq!(toolbar_from_large.layout.least[1], expected.small_button);
                let large_from_small = View::from(button::<()>("Continue").small().large());
                assert_eq!(large_from_small.layout.least[1], expected.large_button);

                let toolbar = View::from(button::<()>("Save").on_toolbar()).styled_in(&style);
                assert_eq!(toolbar.layout.least[1], expected.small_button);

                let toolbar_icon =
                    View::from(icon_button::<()>("list-add-symbolic", "Add").on_toolbar())
                        .styled_in(&style);
                assert_eq!(
                    toolbar_icon.layout.least,
                    [expected.small_button, expected.small_button]
                );

                assert_eq!(crate::navigation::capsule_height(), expected.capsule_height);
                assert_eq!(crate::navigation::capsule_radius(), expected.capsule_radius);
                assert_eq!(
                    crate::navigation::capsule_height(),
                    expected.small_button + 2.0 * crate::navigation::CAPSULE_ROOM
                );
            });
        }
    }

    #[test]
    fn app_glass_lifts_plain_suggested_destructive_and_active_buttons_across_schemes() {
        use meridian_canvas::Contrast;
        use meridian_style::{Scheme, Tier};

        for scheme in [Scheme::Light, Scheme::Dark] {
            let app_on = Style::new(Choices {
                scheme,
                app: true,
                glass: true,
                glass_apps: true,
                shadows: true,
                ..Choices::default()
            });
            let app_off = Style::new(Choices {
                scheme,
                app: true,
                glass: true,
                glass_apps: false,
                shadows: true,
                ..Choices::default()
            });
            let shell = Style::new(Choices {
                scheme,
                app: false,
                glass: true,
                glass_apps: true,
                shadows: true,
                ..Choices::default()
            });

            let bar = app_on.app_glass_surface(Tier::Bar);
            let plain = View::from(button::<()>("Cancel")).styled_in(&app_on).look;
            let plain_glass = plain.glass.expect("plain button app glass");
            assert_eq!(plain_glass.frost, bar.frost);
            assert_eq!(
                plain_glass.contrast,
                if bar.dark_content {
                    Contrast::Light
                } else {
                    Contrast::Dark
                }
            );
            assert_eq!(plain.fill, Some(bar.fill.into()));
            assert!(plain.hovered.is_some() && plain.hovered != plain.fill);
            assert!(plain.pressed.is_some() && plain.pressed != plain.hovered);
            assert!(plain.border.is_none() && plain.box_shadow.is_some());

            let active = View::from(button::<()>("Filter").active(true))
                .styled_in(&app_on)
                .look;
            assert!(active.glass.is_some());
            assert_eq!(active.foreground, Some(app_on.accent.color.into()));
            assert!(active.border.is_none() && active.box_shadow.is_some());

            for (btn, token) in [
                (
                    button::<()>("Save").suggested(),
                    app_on.app_glass_suggested(),
                ),
                (
                    button::<()>("Delete").destructive(),
                    app_on.app_glass_destructive(),
                ),
            ] {
                let look = View::from(btn).styled_in(&app_on).look;
                let glass = look.glass.expect("toned button app glass");
                assert_eq!(glass.frost, token.frost);
                assert_eq!(glass.contrast, Contrast::Dark);
                assert_eq!(look.fill, Some(token.fill.into()));
                assert_eq!(look.foreground, Some(token.foreground.into()));
                assert!(look.hovered.is_some() && look.hovered != look.fill);
                assert!(look.pressed.is_some() && look.pressed != look.hovered);
                assert!(look.border.is_none() && look.box_shadow.is_some());
            }

            // App Glass OFF and shell surfaces keep non-glass button styling.
            for other in [&app_off, &shell] {
                for btn in [
                    button::<()>("Cancel"),
                    button("Save").suggested(),
                    button("Delete").destructive(),
                    button("Filter").active(true),
                ] {
                    assert!(View::from(btn).styled_in(other).look.glass.is_none());
                }
            }
        }
    }

    #[test]
    fn flat_toolbar_and_on_glass_buttons_never_nest_app_glass() {
        let app_on = Style::new(Choices {
            app: true,
            glass: true,
            glass_apps: true,
            shadows: true,
            ..Choices::default()
        });

        for btn in [
            button::<()>("Back").flat(),
            button("Filter").flat().active(true),
            button("Cancel").on_toolbar(),
            button("Filter").active(true).on_toolbar(),
            button("Save").suggested().on_toolbar(),
            button("Delete").destructive().on_toolbar(),
            button("Tab").on_glass(),
            button("Save").suggested().on_glass(),
            button("Delete").destructive().on_glass(),
        ] {
            let look = View::from(btn).styled_in(&app_on).look;
            assert!(
                look.glass.is_none(),
                "flat/toolbar/on_glass button must not nest compositor glass"
            );
            assert!(look.box_shadow.is_none());
        }
    }
}
