// Compiled from src/shaders by tests/programs.rs.

pub mod blocks {
    pub const SHADER: meridian_vulkan::Shader = meridian_vulkan::Shader {
        name: "blocks",
        spirv: include_bytes!("blocks.frag.spv"),
        sampled: true,
        second: false,
        params: 32,
    };

    #[derive(Debug, Clone, Copy, Default, PartialEq)]
    pub struct Params {
        pub size: [f32; 2],
        pub origin: [f32; 2],
        pub block: f32,
    }

    impl meridian_vulkan::Params for Params {
        const SIZE: usize = 32;

        fn write(&self, block: &mut [u8]) {
            meridian_vulkan::put(block, 0, &self.size);
            meridian_vulkan::put(block, 8, &self.origin);
            meridian_vulkan::put(block, 16, &[self.block]);
        }
    }
}

pub mod halved {
    pub const SHADER: meridian_vulkan::Shader = meridian_vulkan::Shader {
        name: "halved",
        spirv: include_bytes!("halved.frag.spv"),
        sampled: true,
        second: false,
        params: 0,
    };

}

pub mod halved_first {
    pub const SHADER: meridian_vulkan::Shader = meridian_vulkan::Shader {
        name: "halved_first",
        spirv: include_bytes!("halved_first.frag.spv"),
        sampled: true,
        second: false,
        params: 0,
    };

}

pub mod gaussian {
    pub const SHADER: meridian_vulkan::Shader = meridian_vulkan::Shader {
        name: "gaussian",
        spirv: include_bytes!("gaussian.frag.spv"),
        sampled: true,
        second: false,
        params: 224,
    };

    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct Params {
        pub texel: [f32; 2],
        pub axis: [f32; 2],
        pub center_weight: f32,
        pub pair_count: f32,
        pub taps: [[f32; 4]; 12],
    }

    impl Default for Params {
        fn default() -> Self {
            Self {
                texel: [0.0; 2],
                axis: [0.0; 2],
                center_weight: 0.0,
                pair_count: 0.0,
                taps: [[0.0; 4]; 12],
            }
        }
    }

    impl meridian_vulkan::Params for Params {
        const SIZE: usize = 224;

        fn write(&self, block: &mut [u8]) {
            meridian_vulkan::put(block, 0, &self.texel);
            meridian_vulkan::put(block, 8, &self.axis);
            meridian_vulkan::put(block, 16, &[self.center_weight]);
            meridian_vulkan::put(block, 20, &[self.pair_count]);
            for (at, value) in self.taps.iter().enumerate() { meridian_vulkan::put(block, 32 + at * 16, value); }
        }
    }
}

pub mod gaussian_first {
    pub const SHADER: meridian_vulkan::Shader = meridian_vulkan::Shader {
        name: "gaussian_first",
        spirv: include_bytes!("gaussian_first.frag.spv"),
        sampled: true,
        second: false,
        params: 224,
    };

}

pub mod gaussian_atlas {
    pub const SHADER: meridian_vulkan::Shader = meridian_vulkan::Shader {
        name: "gaussian_atlas",
        spirv: include_bytes!("gaussian_atlas.frag.spv"),
        sampled: true,
        second: false,
        params: 240,
    };

    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct Params {
        pub texel: [f32; 2],
        pub axis: [f32; 2],
        pub center_weight: f32,
        pub pair_count: f32,
        pub taps: [[f32; 4]; 12],
        pub uv_bounds: [f32; 4],
    }

    impl Default for Params {
        fn default() -> Self {
            Self {
                texel: [0.0; 2],
                axis: [0.0; 2],
                center_weight: 0.0,
                pair_count: 0.0,
                taps: [[0.0; 4]; 12],
                uv_bounds: [0.0; 4],
            }
        }
    }

    impl meridian_vulkan::Params for Params {
        const SIZE: usize = 240;

        fn write(&self, block: &mut [u8]) {
            meridian_vulkan::put(block, 0, &self.texel);
            meridian_vulkan::put(block, 8, &self.axis);
            meridian_vulkan::put(block, 16, &[self.center_weight]);
            meridian_vulkan::put(block, 20, &[self.pair_count]);
            for (at, value) in self.taps.iter().enumerate() { meridian_vulkan::put(block, 32 + at * 16, value); }
            meridian_vulkan::put(block, 224, &self.uv_bounds);
        }
    }
}

pub mod gaussian_atlas_first {
    pub const SHADER: meridian_vulkan::Shader = meridian_vulkan::Shader {
        name: "gaussian_atlas_first",
        spirv: include_bytes!("gaussian_atlas_first.frag.spv"),
        sampled: true,
        second: false,
        params: 240,
    };

}

pub mod filtered {
    pub const SHADER: meridian_vulkan::Shader = meridian_vulkan::Shader {
        name: "filtered",
        spirv: include_bytes!("filtered.frag.spv"),
        sampled: true,
        second: false,
        params: 16,
    };

    #[derive(Debug, Clone, Copy, Default, PartialEq)]
    pub struct Params {
        pub brightness: f32,
        pub saturation: f32,
    }

    impl meridian_vulkan::Params for Params {
        const SIZE: usize = 16;

        fn write(&self, block: &mut [u8]) {
            meridian_vulkan::put(block, 0, &[self.brightness]);
            meridian_vulkan::put(block, 4, &[self.saturation]);
        }
    }
}

pub mod filtered_light {
    pub const SHADER: meridian_vulkan::Shader = meridian_vulkan::Shader {
        name: "filtered_light",
        spirv: include_bytes!("filtered_light.frag.spv"),
        sampled: true,
        second: false,
        params: 16,
    };

}

pub mod blur_first {
    pub const SHADER: meridian_vulkan::Shader = meridian_vulkan::Shader {
        name: "blur_first",
        spirv: include_bytes!("blur_first.frag.spv"),
        sampled: true,
        second: false,
        params: 16,
    };

    #[derive(Debug, Clone, Copy, Default, PartialEq)]
    pub struct Params {
        pub texel: [f32; 2],
        pub spread: f32,
    }

    impl meridian_vulkan::Params for Params {
        const SIZE: usize = 16;

        fn write(&self, block: &mut [u8]) {
            meridian_vulkan::put(block, 0, &self.texel);
            meridian_vulkan::put(block, 8, &[self.spread]);
        }
    }
}

pub mod blur_down {
    pub const SHADER: meridian_vulkan::Shader = meridian_vulkan::Shader {
        name: "blur_down",
        spirv: include_bytes!("blur_down.frag.spv"),
        sampled: true,
        second: false,
        params: 16,
    };

}

pub mod blur_up {
    pub const SHADER: meridian_vulkan::Shader = meridian_vulkan::Shader {
        name: "blur_up",
        spirv: include_bytes!("blur_up.frag.spv"),
        sampled: true,
        second: false,
        params: 16,
    };

}

pub mod blur_atlas_first {
    pub const SHADER: meridian_vulkan::Shader = meridian_vulkan::Shader {
        name: "blur_atlas_first",
        spirv: include_bytes!("blur_atlas_first.frag.spv"),
        sampled: true,
        second: false,
        params: 32,
    };

    #[derive(Debug, Clone, Copy, Default, PartialEq)]
    pub struct Params {
        pub texel: [f32; 2],
        pub spread: f32,
        pub uv_bounds: [f32; 4],
    }

    impl meridian_vulkan::Params for Params {
        const SIZE: usize = 32;

        fn write(&self, block: &mut [u8]) {
            meridian_vulkan::put(block, 0, &self.texel);
            meridian_vulkan::put(block, 8, &[self.spread]);
            meridian_vulkan::put(block, 16, &self.uv_bounds);
        }
    }
}

pub mod blur_atlas_down {
    pub const SHADER: meridian_vulkan::Shader = meridian_vulkan::Shader {
        name: "blur_atlas_down",
        spirv: include_bytes!("blur_atlas_down.frag.spv"),
        sampled: true,
        second: false,
        params: 32,
    };

}

pub mod blur_atlas_up {
    pub const SHADER: meridian_vulkan::Shader = meridian_vulkan::Shader {
        name: "blur_atlas_up",
        spirv: include_bytes!("blur_atlas_up.frag.spv"),
        sampled: true,
        second: false,
        params: 32,
    };

}

pub mod glass {
    pub const SHADER: meridian_vulkan::Shader = meridian_vulkan::Shader {
        name: "glass",
        spirv: include_bytes!("glass.frag.spv"),
        sampled: true,
        second: false,
        params: 176,
    };

    #[derive(Debug, Clone, Copy, Default, PartialEq)]
    pub struct Params {
        pub blur_size: [f32; 2],
        pub shape_origin: [f32; 2],
        pub shape_size: [f32; 2],
        pub radii: [f32; 4],
        pub fade: f32,
        pub contrast: f32,
        pub clarity: f32,
        pub white: f32,
        pub bezel: f32,
        pub bend: f32,
        pub runs_on: [f32; 4],
        pub upright: f32,
        pub scale: f32,
        pub rimmed: f32,
        pub lens: f32,
        pub refraction: f32,
        pub normalize_alpha: f32,
        pub thickness: f32,
        pub clip_origin: [f32; 2],
        pub clip_size: [f32; 2],
        pub clip_radii: [f32; 4],
        pub surface_tint: [f32; 4],
    }

    impl meridian_vulkan::Params for Params {
        const SIZE: usize = 176;

        fn write(&self, block: &mut [u8]) {
            meridian_vulkan::put(block, 0, &self.blur_size);
            meridian_vulkan::put(block, 8, &self.shape_origin);
            meridian_vulkan::put(block, 16, &self.shape_size);
            meridian_vulkan::put(block, 32, &self.radii);
            meridian_vulkan::put(block, 48, &[self.fade]);
            meridian_vulkan::put(block, 52, &[self.contrast]);
            meridian_vulkan::put(block, 56, &[self.clarity]);
            meridian_vulkan::put(block, 60, &[self.white]);
            meridian_vulkan::put(block, 64, &[self.bezel]);
            meridian_vulkan::put(block, 68, &[self.bend]);
            meridian_vulkan::put(block, 80, &self.runs_on);
            meridian_vulkan::put(block, 96, &[self.upright]);
            meridian_vulkan::put(block, 100, &[self.scale]);
            meridian_vulkan::put(block, 104, &[self.rimmed]);
            meridian_vulkan::put(block, 108, &[self.lens]);
            meridian_vulkan::put(block, 112, &[self.refraction]);
            meridian_vulkan::put(block, 116, &[self.normalize_alpha]);
            meridian_vulkan::put(block, 120, &[self.thickness]);
            meridian_vulkan::put(block, 128, &self.clip_origin);
            meridian_vulkan::put(block, 136, &self.clip_size);
            meridian_vulkan::put(block, 144, &self.clip_radii);
            meridian_vulkan::put(block, 160, &self.surface_tint);
        }
    }
}

pub mod glass_inside {
    pub const SHADER: meridian_vulkan::Shader = meridian_vulkan::Shader {
        name: "glass_inside",
        spirv: include_bytes!("glass_inside.frag.spv"),
        sampled: true,
        second: false,
        params: 176,
    };

}

pub mod turned {
    pub const SHADER: meridian_vulkan::Shader = meridian_vulkan::Shader {
        name: "turned",
        spirv: include_bytes!("turned.frag.spv"),
        sampled: true,
        second: false,
        params: 80,
    };

    #[derive(Debug, Clone, Copy, Default, PartialEq)]
    pub struct Params {
        pub turn: [[f32; 3]; 3],
        pub bounds: [f32; 4],
        pub size: [f32; 2],
    }

    impl meridian_vulkan::Params for Params {
        const SIZE: usize = 80;

        fn write(&self, block: &mut [u8]) {
            meridian_vulkan::put_mat3(block, 0, &self.turn);
            meridian_vulkan::put(block, 48, &self.bounds);
            meridian_vulkan::put(block, 64, &self.size);
        }
    }
}

