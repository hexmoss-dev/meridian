// Compiled from src/shaders by tests/programs.rs.

pub mod glyphs {
    pub const SHADER: meridian_vulkan::Shader = meridian_vulkan::Shader {
        name: "glyphs",
        spirv: include_bytes!("glyphs.frag.spv"),
        sampled: true,
        second: false,
        params: 1072,
    };

    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct Params {
        pub color: [f32; 4],
        pub area: [f32; 2],
        pub page: [f32; 2],
        pub count: f32,
        pub places: [[f32; 4]; 32],
        pub sources: [[f32; 4]; 32],
    }

    impl Default for Params {
        fn default() -> Self {
            Self {
                color: [0.0; 4],
                area: [0.0; 2],
                page: [0.0; 2],
                count: 0.0,
                places: [[0.0; 4]; 32],
                sources: [[0.0; 4]; 32],
            }
        }
    }

    impl meridian_vulkan::Params for Params {
        const SIZE: usize = 1072;

        fn write(&self, block: &mut [u8]) {
            meridian_vulkan::put(block, 0, &self.color);
            meridian_vulkan::put(block, 16, &self.area);
            meridian_vulkan::put(block, 24, &self.page);
            meridian_vulkan::put(block, 32, &[self.count]);
            for (at, value) in self.places.iter().enumerate() { meridian_vulkan::put(block, 48 + at * 16, value); }
            for (at, value) in self.sources.iter().enumerate() { meridian_vulkan::put(block, 560 + at * 16, value); }
        }
    }
}

pub mod glyphs_shadow {
    pub const SHADER: meridian_vulkan::Shader = meridian_vulkan::Shader {
        name: "glyphs_shadow",
        spirv: include_bytes!("glyphs_shadow.frag.spv"),
        sampled: true,
        second: false,
        params: 1104,
    };

    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct Params {
        pub color: [f32; 4],
        pub area: [f32; 2],
        pub page: [f32; 2],
        pub count: f32,
        pub places: [[f32; 4]; 32],
        pub sources: [[f32; 4]; 32],
        pub shadow_color: [f32; 4],
        pub shadow_offset: [f32; 2],
        pub shadow_radius: f32,
    }

    impl Default for Params {
        fn default() -> Self {
            Self {
                color: [0.0; 4],
                area: [0.0; 2],
                page: [0.0; 2],
                count: 0.0,
                places: [[0.0; 4]; 32],
                sources: [[0.0; 4]; 32],
                shadow_color: [0.0; 4],
                shadow_offset: [0.0; 2],
                shadow_radius: 0.0,
            }
        }
    }

    impl meridian_vulkan::Params for Params {
        const SIZE: usize = 1104;

        fn write(&self, block: &mut [u8]) {
            meridian_vulkan::put(block, 0, &self.color);
            meridian_vulkan::put(block, 16, &self.area);
            meridian_vulkan::put(block, 24, &self.page);
            meridian_vulkan::put(block, 32, &[self.count]);
            for (at, value) in self.places.iter().enumerate() { meridian_vulkan::put(block, 48 + at * 16, value); }
            for (at, value) in self.sources.iter().enumerate() { meridian_vulkan::put(block, 560 + at * 16, value); }
            meridian_vulkan::put(block, 1072, &self.shadow_color);
            meridian_vulkan::put(block, 1088, &self.shadow_offset);
            meridian_vulkan::put(block, 1096, &[self.shadow_radius]);
        }
    }
}

pub mod colr_fill {
    pub const SHADER: meridian_vulkan::Shader = meridian_vulkan::Shader {
        name: "colr_fill",
        spirv: include_bytes!("colr_fill.frag.spv"),
        sampled: true,
        second: false,
        params: 880,
    };

    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct Params {
        pub area: [f32; 2],
        pub origin: [f32; 2],
        pub clipped: [f32; 2],
        pub clip_count: f32,
        pub clip_places: [[f32; 4]; 4],
        pub clip_sizes: [[f32; 4]; 4],
        pub kind: f32,
        pub extend: f32,
        pub across: [f32; 4],
        pub down: [f32; 4],
        pub geometry: [f32; 4],
        pub radii: [f32; 2],
        pub stop_count: f32,
        pub offsets: [[f32; 4]; 8],
        pub colors: [[f32; 4]; 32],
    }

    impl Default for Params {
        fn default() -> Self {
            Self {
                area: [0.0; 2],
                origin: [0.0; 2],
                clipped: [0.0; 2],
                clip_count: 0.0,
                clip_places: [[0.0; 4]; 4],
                clip_sizes: [[0.0; 4]; 4],
                kind: 0.0,
                extend: 0.0,
                across: [0.0; 4],
                down: [0.0; 4],
                geometry: [0.0; 4],
                radii: [0.0; 2],
                stop_count: 0.0,
                offsets: [[0.0; 4]; 8],
                colors: [[0.0; 4]; 32],
            }
        }
    }

    impl meridian_vulkan::Params for Params {
        const SIZE: usize = 880;

        fn write(&self, block: &mut [u8]) {
            meridian_vulkan::put(block, 0, &self.area);
            meridian_vulkan::put(block, 8, &self.origin);
            meridian_vulkan::put(block, 16, &self.clipped);
            meridian_vulkan::put(block, 24, &[self.clip_count]);
            for (at, value) in self.clip_places.iter().enumerate() { meridian_vulkan::put(block, 32 + at * 16, value); }
            for (at, value) in self.clip_sizes.iter().enumerate() { meridian_vulkan::put(block, 96 + at * 16, value); }
            meridian_vulkan::put(block, 160, &[self.kind]);
            meridian_vulkan::put(block, 164, &[self.extend]);
            meridian_vulkan::put(block, 176, &self.across);
            meridian_vulkan::put(block, 192, &self.down);
            meridian_vulkan::put(block, 208, &self.geometry);
            meridian_vulkan::put(block, 224, &self.radii);
            meridian_vulkan::put(block, 232, &[self.stop_count]);
            for (at, value) in self.offsets.iter().enumerate() { meridian_vulkan::put(block, 240 + at * 16, value); }
            for (at, value) in self.colors.iter().enumerate() { meridian_vulkan::put(block, 368 + at * 16, value); }
        }
    }
}

pub mod colr_merge {
    pub const SHADER: meridian_vulkan::Shader = meridian_vulkan::Shader {
        name: "colr_merge",
        spirv: include_bytes!("colr_merge.frag.spv"),
        sampled: true,
        second: false,
        params: 192,
    };

    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct Params {
        pub area: [f32; 2],
        pub origin: [f32; 2],
        pub size: [f32; 2],
        pub source: [f32; 2],
        pub backdrop: [f32; 4],
        pub mode: f32,
        pub clip_count: f32,
        pub clip_places: [[f32; 4]; 4],
        pub clip_sizes: [[f32; 4]; 4],
    }

    impl Default for Params {
        fn default() -> Self {
            Self {
                area: [0.0; 2],
                origin: [0.0; 2],
                size: [0.0; 2],
                source: [0.0; 2],
                backdrop: [0.0; 4],
                mode: 0.0,
                clip_count: 0.0,
                clip_places: [[0.0; 4]; 4],
                clip_sizes: [[0.0; 4]; 4],
            }
        }
    }

    impl meridian_vulkan::Params for Params {
        const SIZE: usize = 192;

        fn write(&self, block: &mut [u8]) {
            meridian_vulkan::put(block, 0, &self.area);
            meridian_vulkan::put(block, 8, &self.origin);
            meridian_vulkan::put(block, 16, &self.size);
            meridian_vulkan::put(block, 24, &self.source);
            meridian_vulkan::put(block, 32, &self.backdrop);
            meridian_vulkan::put(block, 48, &[self.mode]);
            meridian_vulkan::put(block, 52, &[self.clip_count]);
            for (at, value) in self.clip_places.iter().enumerate() { meridian_vulkan::put(block, 64 + at * 16, value); }
            for (at, value) in self.clip_sizes.iter().enumerate() { meridian_vulkan::put(block, 128 + at * 16, value); }
        }
    }
}

pub mod masked {
    pub const SHADER: meridian_vulkan::Shader = meridian_vulkan::Shader {
        name: "masked",
        spirv: include_bytes!("masked.frag.spv"),
        sampled: true,
        second: false,
        params: 16,
    };

}

pub mod palette {
    pub const SHADER: meridian_vulkan::Shader = meridian_vulkan::Shader {
        name: "palette",
        spirv: include_bytes!("palette.frag.spv"),
        sampled: true,
        second: false,
        params: 64,
    };

    #[derive(Debug, Clone, Copy, Default, PartialEq)]
    pub struct Params {
        pub foreground: [f32; 4],
        pub success: [f32; 4],
        pub warning: [f32; 4],
        pub error: [f32; 4],
    }

    impl meridian_vulkan::Params for Params {
        const SIZE: usize = 64;

        fn write(&self, block: &mut [u8]) {
            meridian_vulkan::put(block, 0, &self.foreground);
            meridian_vulkan::put(block, 16, &self.success);
            meridian_vulkan::put(block, 32, &self.warning);
            meridian_vulkan::put(block, 48, &self.error);
        }
    }
}

pub mod palette_shadow {
    pub const SHADER: meridian_vulkan::Shader = meridian_vulkan::Shader {
        name: "palette_shadow",
        spirv: include_bytes!("palette_shadow.frag.spv"),
        sampled: true,
        second: false,
        params: 128,
    };

    #[derive(Debug, Clone, Copy, Default, PartialEq)]
    pub struct Params {
        pub foreground: [f32; 4],
        pub success: [f32; 4],
        pub warning: [f32; 4],
        pub error: [f32; 4],
        pub area: [f32; 2],
        pub icon_rect: [f32; 4],
        pub shadow_color: [f32; 4],
        pub shadow_offset: [f32; 2],
        pub shadow_radius: f32,
    }

    impl meridian_vulkan::Params for Params {
        const SIZE: usize = 128;

        fn write(&self, block: &mut [u8]) {
            meridian_vulkan::put(block, 0, &self.foreground);
            meridian_vulkan::put(block, 16, &self.success);
            meridian_vulkan::put(block, 32, &self.warning);
            meridian_vulkan::put(block, 48, &self.error);
            meridian_vulkan::put(block, 64, &self.area);
            meridian_vulkan::put(block, 80, &self.icon_rect);
            meridian_vulkan::put(block, 96, &self.shadow_color);
            meridian_vulkan::put(block, 112, &self.shadow_offset);
            meridian_vulkan::put(block, 120, &[self.shadow_radius]);
        }
    }
}

