//! Rules for windows as they open, by app, title and tag: which workspace
//! they go to, how large and where, and how they are kept.

use meridian_config::groups;

/// What a rule does to the windows it matches; what it leaves out stays as
/// it would be.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WindowRule {
    /// Matched whole, whatever the case; empty matches every app.
    pub app_id: String,
    /// Found anywhere in the title; empty matches every title.
    pub title: String,
    /// Matched whole: the tag the app gives the window over
    /// xdg-toplevel-tag, which stays as its title changes; empty matches
    /// every window.
    pub tag: String,
    /// Counted from one.
    pub workspace: Option<usize>,
    /// Of what the client draws, the titlebar aside.
    pub size: Option<(i32, i32)>,
    /// From the top left corner of what the output leaves windows.
    pub position: Option<(i32, i32)>,
    pub maximized: bool,
    pub above: bool,
    pub sticky: bool,
    /// Below one.
    pub opacity: Option<f64>,
    /// Meridian's titlebar on it, or none, whatever the client asks for.
    pub titlebar: Option<bool>,
    /// Meridian's shadow and corners on it, or none, whatever it looks
    /// like.
    pub shadow: Option<bool>,
    /// Black in screenshots, recordings and screen sharing.
    pub hidden_from_captures: bool,
    /// Seamless refresh-rate cap in hertz while this window is active.
    pub refresh_cap: Option<u32>,
}

/// The least opacity a rule can give, so a window is never lost.
const MIN_OPACITY: f64 = 0.1;

impl WindowRule {
    pub(crate) fn matches(&self, app_id: &str, title: &str, tag: &str) -> bool {
        (self.app_id.is_empty() || self.app_id.eq_ignore_ascii_case(app_id))
            && title.contains(&self.title)
            && (self.tag.is_empty() || self.tag == tag)
    }

    fn from_kept(kept: &groups::WindowRule) -> Self {
        let pair = |first: Option<i32>, second: Option<i32>| Some((first?, second?));
        Self {
            app_id: kept.app_id.clone(),
            title: kept.title.clone(),
            tag: kept.tag.clone(),
            workspace: kept
                .workspace
                .filter(|&number| number > 0)
                .and_then(|number| usize::try_from(number).ok())
                .map(|number| number.min(crate::workspaces::MAX_WORKSPACES)),
            size: pair(kept.width, kept.height).filter(|&(width, height)| width > 0 && height > 0),
            position: pair(kept.x, kept.y),
            maximized: kept.maximized,
            above: kept.above,
            sticky: kept.sticky,
            opacity: kept
                .opacity
                .filter(|&opacity| opacity < 1.0)
                .map(|opacity| opacity.max(MIN_OPACITY)),
            titlebar: kept.titlebar,
            shadow: kept.shadow,
            hidden_from_captures: kept.hidden_from_captures,
            refresh_cap: kept.refresh_cap.filter(|&hz| hz > 0),
        }
    }
}

/// The rules of the window rules' file.
pub fn read_window_rules(kept: &groups::WindowRules) -> Vec<WindowRule> {
    kept.rules.iter().map(WindowRule::from_kept).collect()
}

/// Every rule matching a window, taken together: later rules over earlier
/// ones where both say.
pub fn window_rule(
    rules: &[WindowRule],
    app_id: &str,
    title: &str,
    tag: &str,
) -> Option<WindowRule> {
    rules
        .iter()
        .filter(|rule| rule.matches(app_id, title, tag))
        .cloned()
        .reduce(|earlier, later| WindowRule {
            workspace: later.workspace.or(earlier.workspace),
            size: later.size.or(earlier.size),
            position: later.position.or(earlier.position),
            maximized: later.maximized || earlier.maximized,
            above: later.above || earlier.above,
            sticky: later.sticky || earlier.sticky,
            opacity: later.opacity.or(earlier.opacity),
            titlebar: later.titlebar.or(earlier.titlebar),
            shadow: later.shadow.or(earlier.shadow),
            hidden_from_captures: later.hidden_from_captures || earlier.hidden_from_captures,
            refresh_cap: later.refresh_cap.or(earlier.refresh_cap),
            ..later
        })
}

#[cfg(test)]
mod tests;
