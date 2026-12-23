use super::*;

fn test_planes<'a>(luma_samples: &'a [u8], chroma: Option<[Plane<'a>; 2]>) -> Planes<'a> {
    Planes {
        luma: Plane {
            samples: luma_samples,
            stride: 2,
            width: 2,
            height: 2,
        },
        chroma,
        layout: Chroma::Half,
        depth: 8,
        siting: Siting::Centre,
        colour: Colour {
            primaries: 1,
            transfer: 13,
            matrix: 1,
            full_range: true,
        },
    }
}

#[test]
fn paint_rejects_zero_width_chroma_without_panicking() {
    let luma = [128_u8; 4];
    let empty = Plane {
        samples: &[],
        stride: 0,
        width: 0,
        height: 2,
    };
    let planes = test_planes(&luma, Some([empty, empty]));
    let mut picture = Picture {
        width: 2,
        height: 2,
        pixels: vec![0; 16],
    };
    assert!(matches!(
        paint(&planes, None, &mut picture, (0, 0)),
        Err(HeifError::Size {
            width: 0,
            height: 2
        })
    ));
}

#[test]
fn samples_row_handles_overflowing_stride_without_panicking() {
    let samples = Samples {
        samples: &[10, 20, 30, 40],
        stride: 4,
        wide: false,
    };
    let mut levels = [1.0_f32; 4];
    samples.row(usize::MAX, (0.0, 255.0), &mut levels);
    assert!(levels.iter().all(|&level| level.to_bits() == 0));
}

#[test]
fn paint_rejects_short_target_buffer_without_panicking() {
    let luma = [128_u8; 4];
    let planes = test_planes(&luma, None);
    let mut picture = Picture {
        width: 2,
        height: 2,
        pixels: vec![0; 4],
    };
    assert!(matches!(
        paint(&planes, None, &mut picture, (0, 0)),
        Err(HeifError::Size { .. })
    ));
}
