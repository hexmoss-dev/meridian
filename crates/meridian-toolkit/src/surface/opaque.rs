use super::{Bounds, WindowSurface};

impl WindowSurface {
    pub(crate) fn window_corners(&self) -> u32 {
        self.corners.get()
    }

    pub(crate) fn set_opaque_region(&self, region: Option<Vec<Bounds>>) {
        let region = region
            .filter(|parts| !parts.is_empty() && parts.iter().all(|&(_, _, w, h)| w > 0 && h > 0));
        let mut current = self.opaque_region.borrow_mut();
        if *current == region {
            return;
        }
        let painted = &self.painted;
        match &region {
            None => painted.surface.set_opaque_region(None),
            Some(parts) => {
                let shared = painted.display.shared();
                let made = shared.globals.compositor.create_region(&shared.handle, ());
                for &(x, y, width, height) in parts {
                    made.add(x, y, width, height);
                }
                painted.surface.set_opaque_region(Some(&made));
                made.destroy();
            }
        }
        *current = region;
        painted.told().uncommitted = true;
    }
}
