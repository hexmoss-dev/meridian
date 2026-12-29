//! The toolkit's own looks for a widget.

use meridian_style::Tier;

use crate::{
    controls,
    view::{Glass, Look, Paint, Widget},
};

pub(crate) const fn app_glass_active(style: &meridian_style::Style) -> bool {
    style.glass || style.app_glass()
}

pub(crate) fn surface_glass(style: &meridian_style::Style, tier: Tier) -> meridian_style::Glass {
    if style.app_glass() && !style.glass {
        style.app_glass_surface(tier)
    } else {
        style.glass(tier)
    }
}

fn apply_surface_part(
    look: &mut Look,
    style: &meridian_style::Style,
    tier: Tier,
    pane: Glass,
    plain: meridian_style::Card,
) {
    let use_glass = match tier {
        Tier::Bar | Tier::Card | Tier::Menu => app_glass_active(style),
        Tier::Dialog | Tier::Backdrop => style.glass,
    };
    let glass = surface_glass(style, tier);
    let floating_rim = matches!(tier, Tier::Card | Tier::Menu);
    if use_glass {
        look.glass = Some(pane);
        look.fill = Some(glass.fill.into());
        look.foreground = Some(glass.foreground.into());
        look.border = None;
        look.surface_rim = floating_rim.then(|| style.floating_rim());
    } else if tier == Tier::Backdrop {
        look.glass = None;
        look.fill = Some(style.backdrop.background.into());
        look.foreground = Some(style.card.foreground.into());
        look.border = None;
        look.surface_rim = None;
    } else {
        look.glass = None;
        look.fill = Some(plain.background.into());
        look.foreground = Some(plain.foreground.into());
        look.border = (!floating_rim).then(|| (1.0, plain.rim.into()));
        look.surface_rim = floating_rim.then(|| style.floating_rim());
    }
    if let Some(depth) = glass.depth {
        look.box_shadow = Some(controls::cast(depth));
    }
}

pub(crate) fn part(
    look: &mut Look,
    style: &meridian_style::Style,
    tier: Tier,
    plain: meridian_style::Card,
) {
    apply_surface_part(look, style, tier, Glass::for_tier(style, tier), plain);
}

pub(crate) fn app_part(
    look: &mut Look,
    style: &meridian_style::Style,
    tier: Tier,
    plain: meridian_style::Card,
) {
    part(look, style, tier, plain);
}

pub(crate) fn adaptive_bar_part(
    look: &mut Look,
    style: &meridian_style::Style,
    plain: meridian_style::Card,
) {
    apply_surface_part(
        look,
        style,
        Tier::Bar,
        Glass::for_adaptive_bar(style),
        plain,
    );
}

/// Shell surface materials: desktop tiers, control surfaces, and glass.
///
/// Application windows are flat and opaque; this trait is exported under
/// [`crate::surface`] for shell layers and custom components.
pub trait WidgetMaterial: Widget {
    // Materials: the looks of the parts of the desktop and its controls,
    // in the style of the surface the widget shows on.

    /// A part of the desktop of `tier`: glass, tinted and rimmed as the
    /// tier is, where the style has glass, and opaque otherwise, as it
    /// floats over what is under it: a menu, a popover, a tooltip or a
    /// toast as the style's floating parts are, others as an overlay.
    /// Either casts the tier's shadow and sets the color what is on it is
    /// drawn in. Its corners are its own.
    #[must_use]
    fn part(self, tier: Tier) -> Self {
        self.with_view(move |mut view| {
            if matches!(tier, Tier::Card | Tier::Menu) {
                view.look_mut().glass_scope = Some(crate::view::GlassScope::Scheme);
            }
            view.styled(move |look, style| {
                let plain = if tier == Tier::Menu {
                    style.floating
                } else {
                    style.overlay
                };
                controls::part(look, style, tier, plain);
            })
        })
    }

    /// High-transmission adaptive physical crystal bar plate (for icon-led
    /// docks), keeping backdrop polarity probing for indicator dots.
    #[must_use]
    fn adaptive_bar(self) -> Self {
        self.with_view(move |view| {
            view.styled(move |look, style| adaptive_bar_part(look, style, style.overlay))
        })
    }

    /// A dialog over everything: glass and shadowed as [`Tier::Dialog`]
    /// parts are, and an overlay where the style has no glass.
    #[must_use]
    fn dialog(self) -> Self {
        self.with_view(move |view| {
            view.styled(|look, style| controls::part(look, style, Tier::Dialog, style.overlay))
        })
    }

    /// The glass of a part of `tier` under its fill, for one drawn in
    /// pieces of its own, where the style has glass.
    #[must_use]
    fn tier_glass(self, tier: Tier) -> Self {
        self.with_view(move |view| {
            view.styled(move |look, style| {
                look.glass = style.glass.then(|| Glass::for_tier(style, tier));
            })
        })
    }

    /// Its glass, where it has any, as blurred as the glass of a part of
    /// `tier`: keys over home as blurred as the backdrop, for its icons
    /// and names not to read through them.
    #[must_use]
    fn frost_of(self, tier: Tier) -> Self {
        self.with_view(move |view| {
            view.styled(move |look, style| {
                if let Some(glass) = &mut look.glass {
                    glass.frost = style.glass(tier).frost;
                }
            })
        })
    }

    /// A control filled in shades of the color drawn on it, at rest,
    /// under the pointer and pressed. One `on_glass`, set into a part's
    /// glass, is glass too, a little more blurred and rimmed, and filled
    /// lightly enough for it to show.
    #[must_use]
    fn control(self, on_glass: bool) -> Self {
        self.with_view(move |view| {
            view.styled(move |look, style| controls::control(look, style, on_glass))
        })
    }

    /// A control pressed as its component says, for one whose presses a
    /// view around it reads, as a key of a keyboard: filled at rest or
    /// pressed, and never for the pointer over it.
    #[must_use]
    fn held_control(self, on_glass: bool, pressed: bool) -> Self {
        self.with_view(move |view| {
            view.styled(move |look, style| {
                let shades = style.controls(on_glass && app_glass_active(style));
                let fill = if pressed { shades.pressed } else { shades.fill };
                controls::set_in(look, style, on_glass, fill);
            })
        })
    }

    /// Set into the glass of the part it is on, rimmed, where the style
    /// has glass.
    #[must_use]
    fn inset(self) -> Self {
        self.with_view(move |view| view.styled(controls::inset))
    }

    /// A control with no fill at rest, filled only under the pointer and
    /// pressed.
    #[must_use]
    fn flat_control(self) -> Self {
        self.with_view(move |view| view.styled(controls::flat))
    }

    /// A button of a bar: no fill at rest, filled under the pointer and
    /// pressed, and as pressed while the menu it opens is `open`. One
    /// `on_glass` is set into the bar's glass while it is filled.
    #[must_use]
    fn bar_control(self, on_glass: bool, open: bool) -> Self {
        self.with_view(move |view| {
            view.styled(move |look, style| {
                let on_glass = on_glass && app_glass_active(style);
                let shades = style.controls(on_glass);
                controls::shaded(
                    look,
                    open.then_some(shades.pressed),
                    shades.hover,
                    shades.pressed,
                );
                look.ringless = true;
                if on_glass {
                    look.touched_only = !open;
                    controls::inset(look, style);
                }
            })
        })
    }

    /// A button on a transparent bar with no plate behind it: clear at rest,
    /// lifting onto a floating [`Tier::Bar`] glass pill while hovered, pressed,
    /// focused, or `open`, and falling back to a plain highlight when glass is
    /// off.
    #[must_use]
    fn bar_glass_hover(self, open: bool) -> Self {
        self.with_view(move |view| {
            view.styled(move |look, style| {
                let shades = style.controls(style.glass);
                controls::shaded(
                    look,
                    open.then_some(shades.pressed),
                    shades.hover,
                    shades.pressed,
                );
                look.ringless = true;
                if style.glass {
                    look.glass = Some(Glass::for_adaptive_bar(style));
                    look.touched_only = !open;
                }
            })
        })
    }

    /// A control filled only under the pointer, pressed, or showing the
    /// focus, which it shows by its fill alone, as a menu's item; one
    /// `on_glass` is set into the part's glass only then.
    #[must_use]
    fn item_control(self, on_glass: bool) -> Self {
        self.with_view(move |view| {
            view.styled(move |look, style| {
                let on_glass = on_glass && app_glass_active(style);
                let shades = style.controls(on_glass);
                controls::shaded(look, None, shades.hover, shades.pressed);
                look.focused = Some(Paint::Foreground(shades.hover).into());
                look.ringless = true;
                if on_glass {
                    look.touched_only = true;
                    controls::inset(look, style);
                }
            })
        })
    }

    /// One of icons laid out together, as the apps of a grid: filled only
    /// under the pointer, and in the pressed shade while `chosen`, set into
    /// the glass of what it is on only then. Being chosen is how it shows
    /// the focus, so it has no ring.
    #[must_use]
    fn icon_control(self, chosen: bool) -> Self {
        self.with_view(move |view| {
            view.styled(move |look, style| {
                let shades = style.controls(app_glass_active(style));
                if chosen {
                    look.fill = Some(Paint::Foreground(shades.pressed).into());
                } else {
                    controls::shaded(look, None, shades.fill, shades.fill);
                }
                look.ringless = true;
                look.touched_only = !chosen;
                controls::inset(look, style);
            })
        })
    }

    /// Selected or active control in the accent color; on glass it tints
    /// the backdrop so glass remains visible.
    #[must_use]
    fn chosen(self, on_glass: bool) -> Self {
        self.with_view(move |view| {
            view.styled(move |look, style| controls::chosen(look, style, on_glass))
        })
    }

    /// A tile that is on, or a choice that is chosen, tinted over the glass
    /// it is on; without glass, a tile as it is off, what is on it telling.
    #[must_use]
    fn tile_on(self) -> Self {
        self.with_view(move |view| {
            view.styled(|look, style| {
                if !app_glass_active(style) {
                    controls::control(look, style, true);
                    return;
                }
                let on = style.tile_on();
                controls::inset(look, style);
                look.border = Some((1.0, on.rim.into()));
                look.fill = Some(on.fill.into());
                look.hovered = Some(on.hover.into());
                look.pressed = Some(on.pressed.into());
            })
        })
    }

    /// What is on, lit whatever is behind it, set into the glass of the
    /// part it is on; without glass, plainly in the accent.
    #[must_use]
    fn lit(self) -> Self {
        self.with_view(move |view| {
            view.styled(|look, style| {
                if !app_glass_active(style) {
                    controls::chosen(look, style, false);
                    return;
                }
                let (lit, on) = style.lit();
                controls::inset(look, style);
                look.border = Some((1.0, lit.rim.into()));
                look.fill = Some(lit.fill.into());
                look.hovered = Some(lit.hover.into());
                look.pressed = Some(lit.pressed.into());
                look.foreground = Some(on.into());
            })
        })
    }

    /// A control that destroys what it is for, in the destructive red.
    #[must_use]
    fn destructive(self, on_glass: bool) -> Self {
        self.with_view(move |view| {
            view.styled(move |look, style| controls::destructive(look, style, on_glass))
        })
    }

    /// Theme-toned frosted shell frame that hosts mounted [`Self::crystal_control`]
    /// children, setting `behind_window: true` on shell glass so the frame and
    /// its crystal controls share one blur pyramid.
    #[must_use]
    fn frosted_frame(self) -> Self {
        self.with_view(move |mut view| {
            view.look_mut().glass_scope = Some(crate::view::GlassScope::Scheme);
            view.styled(move |look, style| {
                controls::part(look, style, Tier::Card, style.overlay);
                if style.glass
                    && let Some(glass) = &mut look.glass
                {
                    glass.behind_window = true;
                }
            })
        })
    }

    /// Interactive physical refractive crystal control mounted over a
    /// theme-toned frosted shell frame.
    #[must_use]
    fn crystal_control(self) -> Self {
        self.with_view(move |view| view.styled(controls::crystal_control))
    }
}

impl<W: Widget> WidgetMaterial for W {}
