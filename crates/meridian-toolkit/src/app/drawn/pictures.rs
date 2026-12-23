use meridian_text::Typesetter;

use crate::{
    app::{Drawn, On},
    display::Display,
    draw::Pictures as _,
    tree::Node,
};

/// Maximum post-allocate aspect-fit file picture sync rounds per frame.
const MAX_ASPECT_SYNC_PASSES: usize = 4;

impl Drawn {
    pub(in crate::app) fn allocate_with_file_pictures<M>(
        &mut self,
        on: &On<'_>,
        root: &mut Node<M>,
        display: &Display,
        typesetter: &mut Typesetter,
    ) {
        let content_size = (on.content.width, on.content.height);
        let scale = on.surface.scale();
        sync_cached_file_pictures(root, display);
        self.focus.allocate(root, on.content, typesetter);
        for pass in 0..=MAX_ASPECT_SYNC_PASSES {
            self.pictures.reset_asked();
            if !root.holds.live_aspect {
                break;
            }
            let can_relayout = pass < MAX_ASPECT_SYNC_PASSES;
            let synced = {
                let mut pictures = display.shared().pictures.borrow_mut();
                let mut asking = self.pictures.ask_more(&mut pictures);
                let synced = sync_file_pictures(root, &mut asking, content_size, scale);
                if synced && can_relayout {
                    asking.finish(display);
                }
                synced
            };
            if !synced || !can_relayout {
                break;
            }
            self.focus.allocate(root, on.content, typesetter);
        }
    }
}

fn sync_cached_file_pictures<M>(root: &mut Node<M>, display: &Display) {
    if !root.holds.live_aspect {
        return;
    }
    let _ = root.sync_picture_aspect(&mut |path, _, _| display.picture_size(path));
}

fn picture_query_room((max_w, max_h): (f32, f32), fallback: (f32, f32), scale: f32) -> (f32, f32) {
    let room_w = if max_w.is_finite() { max_w } else { fallback.0 };
    let room_h = if max_h.is_finite() { max_h } else { fallback.1 };
    (room_w * scale, room_h * scale)
}

fn sync_file_pictures<M>(
    root: &mut Node<M>,
    asking: &mut crate::picture::Asking<'_>,
    content_size: (f32, f32),
    scale: f32,
) -> bool {
    if !root.holds.live_aspect {
        return false;
    }
    root.sync_picture_aspect(&mut |path, covering, bounds| {
        asking
            .picture(
                path,
                picture_query_room(bounds, content_size, scale),
                covering,
            )
            .map(|(_, size)| size)
    })
}

pub(super) fn sync_popover_pictures<M>(
    root: &mut Node<M>,
    shown: &mut crate::picture::Shown,
    display: &Display,
    fallback_size: (f32, f32),
    scale: f32,
) {
    if !root.holds.live_aspect {
        return;
    }
    let mut pictures = display.shared().pictures.borrow_mut();
    root.sync_picture_aspect(&mut |path, covering, bounds| {
        shown
            .preload_picture(
                &mut pictures,
                display,
                path,
                picture_query_room(bounds, fallback_size, scale),
                covering,
            )
            .map(|(_, size)| size)
    });
}
