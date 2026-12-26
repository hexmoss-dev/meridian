// Compiled from src/shaders by tests/programs.rs, fingerprint 8502acea66a3d28e.

include!("scene.rs");
include!("text.rs");
include!("glass.rs");

/// Every shader, to make known to the renderer.
pub const ALL: [&meridian_vulkan::Shader; 38] = [&rounded_texture::SHADER, &rounded_texture_converted::SHADER, &rounded_rect::SHADER, &box_shadow::SHADER, &premultiply::SHADER, &symbolic::SHADER, &symbolic_shadow::SHADER, &spinner::SHADER, &raster_16::SHADER, &raster_64::SHADER, &raster_256::SHADER, &covered::SHADER, &covered_even_odd::SHADER, &glyphs::SHADER, &glyphs_shadow::SHADER, &colr_fill::SHADER, &colr_merge::SHADER, &masked::SHADER, &palette::SHADER, &palette_shadow::SHADER, &blocks::SHADER, &halved::SHADER, &halved_first::SHADER, &gaussian::SHADER, &gaussian_first::SHADER, &gaussian_atlas::SHADER, &gaussian_atlas_first::SHADER, &filtered::SHADER, &filtered_light::SHADER, &blur_first::SHADER, &blur_down::SHADER, &blur_up::SHADER, &blur_atlas_first::SHADER, &blur_atlas_down::SHADER, &blur_atlas_up::SHADER, &glass::SHADER, &glass_inside::SHADER, &turned::SHADER];
