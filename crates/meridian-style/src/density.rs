/// Static spacing and control sizing tier across apps and shell surfaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Density {
    Compact,
    #[default]
    Default,
    Comfortable,
}

/// Control, toolbar, row, and menu dimensions for one [`Density`] tier.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DensityMetrics {
    pub regular_button: f32,
    pub regular_button_radius: f32,
    pub small_button: f32,
    pub small_button_radius: f32,
    pub large_button: f32,
    pub large_button_radius: f32,
    pub capsule_height: f32,
    pub capsule_radius: f32,
    pub row_height: f32,
    pub row_ends: f32,
    pub sidebar_row: f32,
    pub table_row: f32,
    pub menu_item: f32,
    pub switch_width: f32,
    pub switch_height: f32,
    pub switch_knob_off: f32,
    pub switch_knob_on: f32,
    pub slider_height: f32,
    pub slider_track: f32,
    pub slider_knob: f32,
}

impl Density {
    pub const ALL: [Self; 3] = [Self::Compact, Self::Default, Self::Comfortable];

    /// Control and row dimensions for this density tier.
    #[must_use]
    pub const fn metrics(self) -> DensityMetrics {
        match self {
            Self::Compact => DensityMetrics {
                regular_button: 30.0,
                regular_button_radius: 8.0,
                small_button: 24.0,
                small_button_radius: 6.0,
                large_button: 40.0,
                large_button_radius: 11.0,
                capsule_height: 30.0,
                capsule_radius: 8.0,
                row_height: 38.0,
                row_ends: 5.0,
                sidebar_row: 36.0,
                table_row: 30.0,
                menu_item: 28.0,
                switch_width: 36.0,
                switch_height: 22.0,
                switch_knob_off: 9.0,
                switch_knob_on: 16.0,
                slider_height: 28.0,
                slider_track: 4.0,
                slider_knob: 18.0,
            },
            Self::Default => DensityMetrics {
                regular_button: 34.0,
                regular_button_radius: 9.0,
                small_button: 28.0,
                small_button_radius: 7.0,
                large_button: 44.0,
                large_button_radius: 12.0,
                capsule_height: 34.0,
                capsule_radius: 9.0,
                row_height: 44.0,
                row_ends: 6.0,
                sidebar_row: 40.0,
                table_row: 36.0,
                menu_item: 32.0,
                switch_width: 40.0,
                switch_height: 24.0,
                switch_knob_off: 10.0,
                switch_knob_on: 18.0,
                slider_height: 32.0,
                slider_track: 4.0,
                slider_knob: 20.0,
            },
            Self::Comfortable => DensityMetrics {
                regular_button: 38.0,
                regular_button_radius: 10.0,
                small_button: 32.0,
                small_button_radius: 8.0,
                large_button: 48.0,
                large_button_radius: 13.0,
                capsule_height: 38.0,
                capsule_radius: 10.0,
                row_height: 50.0,
                row_ends: 8.0,
                sidebar_row: 44.0,
                table_row: 42.0,
                menu_item: 36.0,
                switch_width: 44.0,
                switch_height: 26.0,
                switch_knob_off: 11.0,
                switch_knob_on: 20.0,
                slider_height: 36.0,
                slider_track: 5.0,
                slider_knob: 22.0,
            },
        }
    }
}
