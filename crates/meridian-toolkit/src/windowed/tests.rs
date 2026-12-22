mod measure;
mod scroll;

use super::*;
use crate::{Page, label};

struct HideableApp {
    shown: bool,
    extra: bool,
}

impl App for HideableApp {
    type Message = bool;

    fn update(&mut self, shown: bool) {
        self.shown = shown;
    }

    fn body(&self, _: &Context) -> Body<bool> {
        Body::page(Page::new(label("Main")))
    }

    fn windows(&self) -> Vec<ExtraWindow<bool>> {
        if !self.extra {
            return Vec::new();
        }
        vec![ExtraWindow::new("extra", "Extra", |_| {
            Body::page(Page::new(label("Extra body")))
        })]
    }

    fn shows(&self) -> bool {
        self.shown
    }
}
