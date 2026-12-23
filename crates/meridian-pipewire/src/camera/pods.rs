use pipewire::spa::{
    param::video::VideoInfoRaw,
    pod::{ChoiceValue, Object, Property, PropertyFlags, Value},
    sys as spa_sys,
    utils::{Choice, ChoiceEnum, ChoiceFlags, Fraction, Id, Rectangle},
};

use crate::{property, serialized};

use super::DRM_MOD_LINEAR;

/// Builds a PipeWire `SPA_PARAM_EnumFormat` pod for camera video capture (SHM fallback).
#[must_use]
pub fn video_enum_format_pod(width: u32, height: u32, fps: u32) -> Vec<u8> {
    build_video_enum_format_pod(width, height, fps, false)
}

pub(super) fn video_enum_format_dmabuf_pod(width: u32, height: u32, fps: u32) -> Vec<u8> {
    build_video_enum_format_pod(width, height, fps, true)
}

fn build_video_enum_format_pod(
    width: u32,
    height: u32,
    fps: u32,
    with_linear_modifier: bool,
) -> Vec<u8> {
    let formats = Value::Choice(ChoiceValue::Id(Choice(
        ChoiceFlags::empty(),
        ChoiceEnum::Enum {
            default: Id(spa_sys::SPA_VIDEO_FORMAT_NV12),
            alternatives: vec![
                Id(spa_sys::SPA_VIDEO_FORMAT_NV12),
                Id(spa_sys::SPA_VIDEO_FORMAT_I420),
                Id(spa_sys::SPA_VIDEO_FORMAT_BGRx),
                Id(spa_sys::SPA_VIDEO_FORMAT_RGBx),
                Id(spa_sys::SPA_VIDEO_FORMAT_BGRA),
                Id(spa_sys::SPA_VIDEO_FORMAT_RGBA),
                Id(spa_sys::SPA_VIDEO_FORMAT_YUY2),
            ],
        },
    )));
    let size = Value::Choice(ChoiceValue::Rectangle(Choice(
        ChoiceFlags::empty(),
        ChoiceEnum::Range {
            default: Rectangle { width, height },
            min: Rectangle {
                width: 160,
                height: 120,
            },
            max: Rectangle {
                width: 3840,
                height: 2160,
            },
        },
    )));
    let framerate = Value::Choice(ChoiceValue::Fraction(Choice(
        ChoiceFlags::empty(),
        ChoiceEnum::Range {
            default: Fraction { num: fps, denom: 1 },
            min: Fraction { num: 1, denom: 1 },
            max: Fraction { num: 60, denom: 1 },
        },
    )));
    let mut properties = vec![
        property(
            spa_sys::SPA_FORMAT_mediaType,
            Value::Id(Id(spa_sys::SPA_MEDIA_TYPE_video)),
        ),
        property(
            spa_sys::SPA_FORMAT_mediaSubtype,
            Value::Id(Id(spa_sys::SPA_MEDIA_SUBTYPE_raw)),
        ),
        property(spa_sys::SPA_FORMAT_VIDEO_format, formats),
        property(spa_sys::SPA_FORMAT_VIDEO_size, size),
        property(spa_sys::SPA_FORMAT_VIDEO_framerate, framerate),
    ];
    if with_linear_modifier {
        properties.push(Property {
            key: spa_sys::SPA_FORMAT_VIDEO_modifier,
            flags: PropertyFlags::from_bits_truncate(spa_sys::SPA_POD_PROP_FLAG_MANDATORY),
            value: Value::Long(DRM_MOD_LINEAR.cast_signed()),
        });
    }
    let object = Value::Object(Object {
        type_: spa_sys::SPA_TYPE_OBJECT_Format,
        id: spa_sys::SPA_PARAM_EnumFormat,
        properties,
    });
    serialized(&object).unwrap_or_default()
}

pub(super) fn fixated_dmabuf_format_pod(info: &VideoInfoRaw) -> Vec<u8> {
    let mut properties = vec![
        property(
            spa_sys::SPA_FORMAT_mediaType,
            Value::Id(Id(spa_sys::SPA_MEDIA_TYPE_video)),
        ),
        property(
            spa_sys::SPA_FORMAT_mediaSubtype,
            Value::Id(Id(spa_sys::SPA_MEDIA_SUBTYPE_raw)),
        ),
        property(
            spa_sys::SPA_FORMAT_VIDEO_format,
            Value::Id(Id(info.format().as_raw())),
        ),
        property(
            spa_sys::SPA_FORMAT_VIDEO_size,
            Value::Rectangle(info.size()),
        ),
        Property {
            key: spa_sys::SPA_FORMAT_VIDEO_modifier,
            flags: PropertyFlags::from_bits_truncate(spa_sys::SPA_POD_PROP_FLAG_MANDATORY),
            value: Value::Long(DRM_MOD_LINEAR.cast_signed()),
        },
    ];
    let framerate = info.framerate();
    if framerate.denom > 0 {
        properties.push(property(
            spa_sys::SPA_FORMAT_VIDEO_framerate,
            Value::Fraction(framerate),
        ));
    }
    let object = Value::Object(Object {
        type_: spa_sys::SPA_TYPE_OBJECT_Format,
        id: spa_sys::SPA_PARAM_EnumFormat,
        properties,
    });
    serialized(&object).unwrap_or_default()
}

pub(super) fn buffer_params_pod(allow_dmabuf: bool) -> Vec<u8> {
    let mut data_types = (1i32 << spa_sys::SPA_DATA_MemFd) | (1i32 << spa_sys::SPA_DATA_MemPtr);
    if allow_dmabuf {
        data_types |= 1i32 << spa_sys::SPA_DATA_DmaBuf;
    }
    let object = Value::Object(Object {
        type_: spa_sys::SPA_TYPE_OBJECT_ParamBuffers,
        id: spa_sys::SPA_PARAM_Buffers,
        properties: vec![property(
            spa_sys::SPA_PARAM_BUFFERS_dataType,
            Value::Int(data_types),
        )],
    });
    serialized(&object).unwrap_or_default()
}
