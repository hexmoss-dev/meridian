// Compiled from src/shaders by tests/programs.rs.

pub mod rounded_texture {
    pub const SHADER: meridian_vulkan::Shader = meridian_vulkan::Shader {
        name: "rounded_texture",
        spirv: include_bytes!("rounded_texture.frag.spv"),
        sampled: true,
        second: false,
        params: 96,
    };

    #[derive(Debug, Clone, Copy, Default, PartialEq)]
    pub struct Params {
        pub to_shape: [[f32; 3]; 3],
        pub shape_size: [f32; 2],
        pub radii: [f32; 4],
        pub fade: [f32; 4],
    }

    impl meridian_vulkan::Params for Params {
        const SIZE: usize = 96;

        fn write(&self, block: &mut [u8]) {
            meridian_vulkan::put_mat3(block, 0, &self.to_shape);
            meridian_vulkan::put(block, 48, &self.shape_size);
            meridian_vulkan::put(block, 64, &self.radii);
            meridian_vulkan::put(block, 80, &self.fade);
        }
    }
}

pub mod rounded_texture_converted {
    pub const SHADER: meridian_vulkan::Shader = meridian_vulkan::Shader {
        name: "rounded_texture_converted",
        spirv: include_bytes!("rounded_texture_converted.frag.spv"),
        sampled: true,
        second: false,
        params: 208,
    };

    #[derive(Debug, Clone, Copy, Default, PartialEq)]
    pub struct Params {
        pub to_shape: [[f32; 3]; 3],
        pub shape_size: [f32; 2],
        pub radii: [f32; 4],
        pub fade: [f32; 4],
        pub tf: f32,
        pub tf_power: f32,
        pub source_lum: [f32; 3],
        pub output_lum: [f32; 3],
        pub output_luma: [f32; 3],
        pub to_output: [[f32; 3]; 3],
    }

    impl meridian_vulkan::Params for Params {
        const SIZE: usize = 208;

        fn write(&self, block: &mut [u8]) {
            meridian_vulkan::put_mat3(block, 0, &self.to_shape);
            meridian_vulkan::put(block, 48, &self.shape_size);
            meridian_vulkan::put(block, 64, &self.radii);
            meridian_vulkan::put(block, 80, &self.fade);
            meridian_vulkan::put(block, 96, &[self.tf]);
            meridian_vulkan::put(block, 100, &[self.tf_power]);
            meridian_vulkan::put(block, 112, &self.source_lum);
            meridian_vulkan::put(block, 128, &self.output_lum);
            meridian_vulkan::put(block, 144, &self.output_luma);
            meridian_vulkan::put_mat3(block, 160, &self.to_output);
        }
    }
}

pub mod rounded_rect {
    pub const SHADER: meridian_vulkan::Shader = meridian_vulkan::Shader {
        name: "rounded_rect",
        spirv: include_bytes!("rounded_rect.frag.spv"),
        sampled: false,
        second: false,
        params: 112,
    };

    #[derive(Debug, Clone, Copy, Default, PartialEq)]
    pub struct Params {
        pub color: [f32; 4],
        pub bottom: [f32; 4],
        pub direction: [f32; 2],
        pub shape_size: [f32; 2],
        pub radii: [f32; 4],
        pub hollow: f32,
        pub inset: [f32; 4],
        pub inner_radii: [f32; 4],
    }

    impl meridian_vulkan::Params for Params {
        const SIZE: usize = 112;

        fn write(&self, block: &mut [u8]) {
            meridian_vulkan::put(block, 0, &self.color);
            meridian_vulkan::put(block, 16, &self.bottom);
            meridian_vulkan::put(block, 32, &self.direction);
            meridian_vulkan::put(block, 40, &self.shape_size);
            meridian_vulkan::put(block, 48, &self.radii);
            meridian_vulkan::put(block, 64, &[self.hollow]);
            meridian_vulkan::put(block, 80, &self.inset);
            meridian_vulkan::put(block, 96, &self.inner_radii);
        }
    }
}

pub mod box_shadow {
    pub const SHADER: meridian_vulkan::Shader = meridian_vulkan::Shader {
        name: "box_shadow",
        spirv: include_bytes!("box_shadow.frag.spv"),
        sampled: false,
        second: false,
        params: 112,
    };

    #[derive(Debug, Clone, Copy, Default, PartialEq)]
    pub struct Params {
        pub color: [f32; 4],
        pub area: [f32; 2],
        pub shape_origin: [f32; 2],
        pub shape_size: [f32; 2],
        pub shape_radii: [f32; 4],
        pub cast_origin: [f32; 2],
        pub cast_size: [f32; 2],
        pub cast_radii: [f32; 4],
        pub deviation: [f32; 2],
        pub inset: f32,
    }

    impl meridian_vulkan::Params for Params {
        const SIZE: usize = 112;

        fn write(&self, block: &mut [u8]) {
            meridian_vulkan::put(block, 0, &self.color);
            meridian_vulkan::put(block, 16, &self.area);
            meridian_vulkan::put(block, 24, &self.shape_origin);
            meridian_vulkan::put(block, 32, &self.shape_size);
            meridian_vulkan::put(block, 48, &self.shape_radii);
            meridian_vulkan::put(block, 64, &self.cast_origin);
            meridian_vulkan::put(block, 72, &self.cast_size);
            meridian_vulkan::put(block, 80, &self.cast_radii);
            meridian_vulkan::put(block, 96, &self.deviation);
            meridian_vulkan::put(block, 104, &[self.inset]);
        }
    }
}

pub mod premultiply {
    pub const SHADER: meridian_vulkan::Shader = meridian_vulkan::Shader {
        name: "premultiply",
        spirv: include_bytes!("premultiply.frag.spv"),
        sampled: true,
        second: false,
        params: 0,
    };

    #[derive(Debug, Clone, Copy, Default, PartialEq)]
    pub struct Params {
    }

    impl meridian_vulkan::Params for Params {
        const SIZE: usize = 0;

        fn write(&self, block: &mut [u8]) {
            let _ = block;
        }
    }
}

pub mod symbolic {
    pub const SHADER: meridian_vulkan::Shader = meridian_vulkan::Shader {
        name: "symbolic",
        spirv: include_bytes!("symbolic.frag.spv"),
        sampled: true,
        second: false,
        params: 16,
    };

    #[derive(Debug, Clone, Copy, Default, PartialEq)]
    pub struct Params {
        pub color: [f32; 4],
    }

    impl meridian_vulkan::Params for Params {
        const SIZE: usize = 16;

        fn write(&self, block: &mut [u8]) {
            meridian_vulkan::put(block, 0, &self.color);
        }
    }
}

pub mod symbolic_shadow {
    pub const SHADER: meridian_vulkan::Shader = meridian_vulkan::Shader {
        name: "symbolic_shadow",
        spirv: include_bytes!("symbolic_shadow.frag.spv"),
        sampled: true,
        second: false,
        params: 80,
    };

    #[derive(Debug, Clone, Copy, Default, PartialEq)]
    pub struct Params {
        pub color: [f32; 4],
        pub area: [f32; 2],
        pub icon_rect: [f32; 4],
        pub shadow_color: [f32; 4],
        pub shadow_offset: [f32; 2],
        pub shadow_radius: f32,
    }

    impl meridian_vulkan::Params for Params {
        const SIZE: usize = 80;

        fn write(&self, block: &mut [u8]) {
            meridian_vulkan::put(block, 0, &self.color);
            meridian_vulkan::put(block, 16, &self.area);
            meridian_vulkan::put(block, 32, &self.icon_rect);
            meridian_vulkan::put(block, 48, &self.shadow_color);
            meridian_vulkan::put(block, 64, &self.shadow_offset);
            meridian_vulkan::put(block, 72, &[self.shadow_radius]);
        }
    }
}

pub mod spinner {
    pub const SHADER: meridian_vulkan::Shader = meridian_vulkan::Shader {
        name: "spinner",
        spirv: include_bytes!("spinner.frag.spv"),
        sampled: false,
        second: false,
        params: 48,
    };

    #[derive(Debug, Clone, Copy, Default, PartialEq)]
    pub struct Params {
        pub color: [f32; 4],
        pub shape_size: [f32; 2],
        pub radius: f32,
        pub width: f32,
        pub arc: [f32; 2],
    }

    impl meridian_vulkan::Params for Params {
        const SIZE: usize = 48;

        fn write(&self, block: &mut [u8]) {
            meridian_vulkan::put(block, 0, &self.color);
            meridian_vulkan::put(block, 16, &self.shape_size);
            meridian_vulkan::put(block, 24, &[self.radius]);
            meridian_vulkan::put(block, 28, &[self.width]);
            meridian_vulkan::put(block, 32, &self.arc);
        }
    }
}

pub mod raster_16 {
    pub const SHADER: meridian_vulkan::Shader = meridian_vulkan::Shader {
        name: "raster_16",
        spirv: include_bytes!("raster_16.frag.spv"),
        sampled: false,
        second: false,
        params: 288,
    };

    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct Params {
        pub origin: [f32; 2],
        pub size: [f32; 2],
        pub count: f32,
        pub lines: [[f32; 4]; 16],
    }

    impl Default for Params {
        fn default() -> Self {
            Self {
                origin: [0.0; 2],
                size: [0.0; 2],
                count: 0.0,
                lines: [[0.0; 4]; 16],
            }
        }
    }

    impl meridian_vulkan::Params for Params {
        const SIZE: usize = 288;

        fn write(&self, block: &mut [u8]) {
            meridian_vulkan::put(block, 0, &self.origin);
            meridian_vulkan::put(block, 8, &self.size);
            meridian_vulkan::put(block, 16, &[self.count]);
            for (at, value) in self.lines.iter().enumerate() { meridian_vulkan::put(block, 32 + at * 16, value); }
        }
    }
}

pub mod raster_64 {
    pub const SHADER: meridian_vulkan::Shader = meridian_vulkan::Shader {
        name: "raster_64",
        spirv: include_bytes!("raster_64.frag.spv"),
        sampled: false,
        second: false,
        params: 1056,
    };

    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct Params {
        pub origin: [f32; 2],
        pub size: [f32; 2],
        pub count: f32,
        pub lines: [[f32; 4]; 64],
    }

    impl Default for Params {
        fn default() -> Self {
            Self {
                origin: [0.0; 2],
                size: [0.0; 2],
                count: 0.0,
                lines: [[0.0; 4]; 64],
            }
        }
    }

    impl meridian_vulkan::Params for Params {
        const SIZE: usize = 1056;

        fn write(&self, block: &mut [u8]) {
            meridian_vulkan::put(block, 0, &self.origin);
            meridian_vulkan::put(block, 8, &self.size);
            meridian_vulkan::put(block, 16, &[self.count]);
            for (at, value) in self.lines.iter().enumerate() { meridian_vulkan::put(block, 32 + at * 16, value); }
        }
    }
}

pub mod raster_256 {
    pub const SHADER: meridian_vulkan::Shader = meridian_vulkan::Shader {
        name: "raster_256",
        spirv: include_bytes!("raster_256.frag.spv"),
        sampled: false,
        second: false,
        params: 4128,
    };

    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct Params {
        pub origin: [f32; 2],
        pub size: [f32; 2],
        pub count: f32,
        pub lines: [[f32; 4]; 256],
    }

    impl Default for Params {
        fn default() -> Self {
            Self {
                origin: [0.0; 2],
                size: [0.0; 2],
                count: 0.0,
                lines: [[0.0; 4]; 256],
            }
        }
    }

    impl meridian_vulkan::Params for Params {
        const SIZE: usize = 4128;

        fn write(&self, block: &mut [u8]) {
            meridian_vulkan::put(block, 0, &self.origin);
            meridian_vulkan::put(block, 8, &self.size);
            meridian_vulkan::put(block, 16, &[self.count]);
            for (at, value) in self.lines.iter().enumerate() { meridian_vulkan::put(block, 32 + at * 16, value); }
        }
    }
}

pub mod covered {
    pub const SHADER: meridian_vulkan::Shader = meridian_vulkan::Shader {
        name: "covered",
        spirv: include_bytes!("covered.frag.spv"),
        sampled: true,
        second: false,
        params: 0,
    };

}

pub mod covered_even_odd {
    pub const SHADER: meridian_vulkan::Shader = meridian_vulkan::Shader {
        name: "covered_even_odd",
        spirv: include_bytes!("covered_even_odd.frag.spv"),
        sampled: true,
        second: false,
        params: 0,
    };

}

