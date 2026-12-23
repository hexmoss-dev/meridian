//! Multi-process end-to-end session journeys driving real workspace binaries
//! (`meridian`, `meridian-shell`, `meridian-settings`,
//! `xdg-desktop-portal-meridian`, `meridian-keyboard`, `meridian-lock`, and
//! real `meridian-toolkit` apps) together over Wayland, D-Bus, the control
//! socket, and AT-SPI.

mod e2e {
    pub mod appearance;
    pub mod client_app;
    pub mod harness;
    pub mod input_lock;
    pub mod vram_churn;
    pub mod windows_overview;
}
