//! content-type: what a surface says it shows, still pictures, a video or
//! a game.

use wayland_protocols::wp::content_type::v1::server::{
    wp_content_type_manager_v1::{self, WpContentTypeManagerV1},
    wp_content_type_v1::{self, Type, WpContentTypeV1},
};
use wayland_server::{
    Client, DataInit, DisplayHandle, New, Resource, WEnum, protocol::wl_surface::WlSurface,
};

use crate::{
    compositor::{Cacheable, TraversalAction, with_states, with_surface_tree_downward},
    dispatch::{Binds, Requests},
    extension::attach,
    state::State,
};

const VERSION: u32 = 1;

pub fn create_global(display: &DisplayHandle) {
    display.create_global::<State, WpContentTypeManagerV1, _>(VERSION, Manager);
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Content(Type);

impl Default for Content {
    fn default() -> Self {
        Self(Type::None)
    }
}

impl Cacheable for Content {
    fn commit(&mut self) -> Self {
        *self
    }
}

/// What the surface says it shows.
pub fn content_of(surface: &WlSurface) -> Type {
    with_states(surface, |states| {
        states.cached_state.get::<Content>().current().0
    })
}

fn merge_content(current: Type, next: Type) -> Type {
    match next {
        Type::Game => Type::Game,
        Type::Video if current != Type::Game => Type::Video,
        Type::Photo if current == Type::None => Type::Photo,
        _ => current,
    }
}

/// Effective content type across a window's root surface and subsurfaces.
/// `Type::Game` takes precedence over `Type::Video` so games with subsurfaces
/// are never auto-stepped down.
pub fn window_content(root: &WlSurface) -> Type {
    let found = std::cell::Cell::new(Type::None);
    with_surface_tree_downward(
        root,
        &(),
        |_, states, ()| {
            let next = merge_content(
                found.get(),
                states.cached_state.get::<Content>().current().0,
            );
            found.set(next);
            if next == Type::Game {
                TraversalAction::SkipChildren
            } else {
                TraversalAction::DoChildren(())
            }
        },
        |_, _, ()| {},
        |_, _, ()| found.get() != Type::Game,
    );
    found.get()
}

/// How a window's info names what it shows.
pub fn name(content: Type) -> &'static str {
    match content {
        Type::Photo => "photo",
        Type::Video => "video",
        Type::Game => "game",
        _ => "none",
    }
}

#[derive(Debug)]
struct Manager;

impl Binds<WpContentTypeManagerV1> for Manager {
    fn bind(
        &self,
        _state: &mut State,
        _display: &DisplayHandle,
        _client: &Client,
        resource: New<WpContentTypeManagerV1>,
        data_init: &mut DataInit<'_, State>,
    ) {
        data_init.init(resource, Manager);
    }

    fn can_view(&self, _client: &Client) -> bool {
        true
    }
}

impl Requests<WpContentTypeManagerV1> for Manager {
    fn request(
        &self,
        _state: &mut State,
        _client: &Client,
        resource: &WpContentTypeManagerV1,
        request: wp_content_type_manager_v1::Request,
        _display: &DisplayHandle,
        data_init: &mut DataInit<'_, State>,
    ) {
        let wp_content_type_manager_v1::Request::GetSurfaceContentType { id, surface } = request
        else {
            return;
        };
        let object = data_init.init(id, Marking(surface.clone()));
        if !attach(&surface, &object) {
            resource.post_error(
                wp_content_type_manager_v1::Error::AlreadyConstructed,
                "the surface has a content type object",
            );
        }
    }
}

#[derive(Debug)]
struct Marking(WlSurface);

impl Marking {
    fn set(&self, content: Type) {
        if self.0.is_alive() {
            with_states(&self.0, |states| {
                states.cached_state.get::<Content>().pending().0 = content;
            });
        }
    }
}

impl Requests<WpContentTypeV1> for Marking {
    fn request(
        &self,
        _state: &mut State,
        _client: &Client,
        _resource: &WpContentTypeV1,
        request: wp_content_type_v1::Request,
        _display: &DisplayHandle,
        _data_init: &mut DataInit<'_, State>,
    ) {
        match request {
            wp_content_type_v1::Request::SetContentType {
                content_type: WEnum::Value(content),
            } => self.set(content),
            // The surface shows nothing in particular from its next commit.
            wp_content_type_v1::Request::Destroy => self.set(Type::None),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compositor::test_surfaces::SurfaceTree;

    fn set_current(surface: &WlSurface, content: Type) {
        with_states(surface, |states| {
            states.cached_state.get::<Content>().current().0 = content;
        });
    }

    #[test]
    fn window_content_reads_root_and_subsurfaces_without_reentrant_lock() {
        let tree = SurfaceTree::new();
        let root = tree.surface();
        assert_eq!(window_content(&root), Type::None);

        set_current(&root, Type::Photo);
        assert_eq!(window_content(&root), Type::Photo);

        set_current(&root, Type::Video);
        assert_eq!(window_content(&root), Type::Video);

        let video_child = tree.subsurface(&root);
        set_current(&root, Type::None);
        set_current(&video_child, Type::Video);
        assert_eq!(window_content(&root), Type::Video);

        let game_child = tree.subsurface(&video_child);
        set_current(&game_child, Type::Game);
        assert_eq!(window_content(&root), Type::Game);

        set_current(&root, Type::Game);
        set_current(&game_child, Type::Video);
        assert_eq!(window_content(&root), Type::Game);
    }
}
