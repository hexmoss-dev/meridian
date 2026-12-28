//! Meridian's protocols, as clients speak them: `meridian_canvas_v1` at
//! the root.

pub use meridian_protocols::{
    app_menu::client as app_menu, canvas::client::*, haptics::client as haptics,
};
