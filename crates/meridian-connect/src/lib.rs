//! `meridian-connect`: mutually authenticated peer discovery, file/folder/link
//! transfers, and clipboard sync over LAN and Tailscale.

pub mod clipboard;
pub mod crypto;
pub mod dbus;
pub mod identity;
pub mod mdns;
pub mod protocol;
pub mod service;
pub mod transfer;
pub mod transfers_bus;
