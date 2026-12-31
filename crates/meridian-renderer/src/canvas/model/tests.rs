use std::time::{Duration, Instant};

use meridian_canvas::{Animation, Channel, Curve, Edit, Group, NodeData, NodeId};

use super::{Model, Pace, speed};

#[test]
fn an_animation_asked_of_comes_to_rest_when_it_ends_and_only_it_is_waited_for() {
    let node = NodeId(std::num::NonZeroU32::MIN);
    let fade = |target, cookie| {
        Edit::Animate(Animation {
            node,
            channel: Channel::Opacity,
            target: [target, 0.0, 0.0, 0.0],
            velocity: None,
            curve: Curve::Spring { response: 0.3 },
            cookie,
        })
    };
    let mut bytes = Vec::new();
    Edit::Node {
        id: node,
        node: NodeData::Group(Group::default()),
    }
    .write(&mut bytes);
    fade(0.5, 0).write(&mut bytes);
    let now = Instant::now();
    let mut model = Model::default();
    let (started, refused) = model.apply(&bytes, now, Pace::default());
    assert!(started && refused.is_none());
    assert_eq!(model.settles_at(), None, "nothing asked to hear of it");

    let mut bytes = Vec::new();
    fade(0.0, 7).write(&mut bytes);
    model.apply(&bytes, now, Pace::default());
    let rests = model.settles_at().expect("the fade asked of");
    assert!(rests > now);
    let mut told = Vec::new();
    let before = rests
        .checked_sub(Duration::from_millis(1))
        .expect("it rests after it started");
    model.settle(before, |cookie| told.push(cookie));
    assert!(told.is_empty(), "still on its way");
    model.settle(rests, |cookie| told.push(cookie));
    assert_eq!(told, [7]);
    assert_eq!(model.settles_at(), None);
}

#[test]
fn asked_for_less_motion_a_fade_plays_and_a_pulse_or_a_move_rests() {
    let animation = |channel, curve| Animation {
        node: NodeId(std::num::NonZeroU32::MIN),
        channel,
        target: [1.0, 0.0, 0.0, 0.0],
        velocity: None,
        curve,
        cookie: 0,
    };
    let fade = animation(Channel::Opacity, Curve::Spring { response: 0.3 });
    let pulse = animation(
        Channel::Opacity,
        Curve::Sweep {
            span: [-0.7, 0.0, 0.0, 0.0],
            travel: 0.7,
            wait: 0.0,
        },
    );
    let slide = animation(Channel::Translation, Curve::Spring { response: 0.3 });
    let reduced = Pace {
        reduced: true,
        ..Pace::default()
    };
    assert!(speed(&fade, reduced).is_finite());
    assert!(speed(&pulse, reduced).is_infinite());
    assert!(speed(&slide, reduced).is_infinite());
    assert!(speed(&pulse, Pace::default()).is_finite());
}

#[test]
fn draw_for_keeps_canonical_scale_across_stretch_rounding_jitter() {
    let mut model = Model::default();
    let base = super::Sight {
        scale: super::Scale::from((2.0, 2.0)),
        target: super::Target::SDR,
        display: true,
    };
    assert_eq!(model.draw_for(base), super::Scale::from((2.0, 2.0)));
    // Simulate `(2.0 * stretch) / stretch` drifting by 1 ULP.
    let jittered = super::Sight {
        scale: super::Scale::from((2.0_f64.next_down(), 2.0_f64.next_up())),
        ..base
    };
    assert_eq!(model.draw_for(jittered), super::Scale::from((2.0, 2.0)));
}

#[test]
fn image_slot_present_preserves_identity_and_tracks_partial_damage() {
    let _lock = crate::gpu::testing::lock();
    let device = meridian_vulkan::Device::open(None, meridian_vulkan::Priority::Normal, false)
        .expect("device");
    let mut renderer = meridian_vulkan::Renderer::new(&device).expect("renderer");
    let fourcc = drm_fourcc::DrmFourcc::Argb8888 as u32;
    let pixels = vec![0u8; 64 * 64 * 4];
    let tex_a = renderer
        .import_memory(pixels.as_slice(), fourcc, (64, 64), 64 * 4, false)
        .expect("tex_a");
    let tex_b = renderer
        .import_memory(pixels.as_slice(), fourcc, (64, 64), 64 * 4, false)
        .expect("tex_b");

    let mut resources = super::Resources::default();
    resources.set_image(
        1,
        super::Image {
            texture: tex_a,
            held: None,
            content: None,
        },
    );
    resources.set_image(
        2,
        super::Image {
            texture: tex_b,
            held: None,
            content: None,
        },
    );
    resources.create_image_slot(10);
    assert!(resources.image_handle_used(10));

    assert!(resources.present_slot(10, 1, None, Vec::new()));
    let first = resources
        .image(super::ImageId(10))
        .expect("slot after first present")
        .content
        .as_ref()
        .expect("slot content")
        .clone();

    let partial = super::Rectangle::new((8, 12).into(), (16, 20).into());
    assert!(resources.present_slot(10, 2, None, vec![partial]));
    let second = resources
        .image(super::ImageId(10))
        .expect("slot after second present")
        .content
        .as_ref()
        .expect("slot content")
        .clone();

    assert!(std::rc::Rc::ptr_eq(&first.history, &second.history));
    assert!(first.across_textures && second.across_textures);
    let since = second
        .history
        .since(first.count)
        .expect("damage since first");
    assert_eq!(since, vec![partial]);
}

#[test]
fn set_pace_updates_spinner_animating_state_without_new_edits() {
    use meridian_canvas::{Edit, NodeData, NodeId, Rect, Spinner};

    let t0 = Instant::now();
    let reduced = super::Pace {
        speed: 1.0,
        reduced: true,
        ..super::Pace::default()
    };
    let mut bytes = Vec::new();
    let id = NodeId(std::num::NonZeroU32::MIN);
    Edit::Node {
        id,
        node: NodeData::Spinner(Spinner {
            rect: Rect {
                x: 0.0,
                y: 0.0,
                width: 24.0,
                height: 24.0,
            },
            color: [1.0, 1.0, 1.0, 1.0],
        }),
    }
    .write(&mut bytes);
    let mut model = Model::default();
    let (_, refused) = model.apply(&bytes, t0, reduced);
    assert!(refused.is_none());
    model.spinning = true;
    assert!(!model.animating(), "resting under reduced motion");

    model.set_pace(super::Pace::default(), t0 + Duration::from_millis(100));
    assert!(
        model.animating(),
        "resumes spinning immediately once pace allows motion"
    );
}

#[test]
fn magnetic_fan_pace_allows_spatial_overshoot_while_keeping_opacity_critically_damped() {
    use meridian_canvas::MotionStyle;

    let node = NodeId(std::num::NonZeroU32::MIN);
    let mut bytes = Vec::new();
    Edit::Node {
        id: node,
        node: NodeData::Group(Group::default()),
    }
    .write(&mut bytes);
    Edit::Animate(Animation {
        node,
        channel: Channel::Translation,
        target: [100.0, 0.0, 0.0, 0.0],
        velocity: None,
        curve: Curve::Spring { response: 0.4 },
        cookie: 0,
    })
    .write(&mut bytes);
    Edit::Animate(Animation {
        node,
        channel: Channel::Opacity,
        target: [0.0, 0.0, 0.0, 0.0],
        velocity: None,
        curve: Curve::Spring { response: 0.4 },
        cookie: 0,
    })
    .write(&mut bytes);

    let start = Instant::now();
    let mut model = Model::default();
    let pace = Pace {
        style: MotionStyle::MagneticFan,
        ..Pace::default()
    };
    let (started, refused) = model.apply(&bytes, start, pace);
    assert!(started && refused.is_none());

    let mut max_tx = 0.0_f32;
    let mut min_opacity = 1.0_f32;
    for msec in (10..=900).step_by(10) {
        let now = start + Duration::from_millis(msec);
        if let Some(motion) = model.motions.get(&(node, Channel::Translation)) {
            max_tx = max_tx.max(motion.value(now)[0]);
        }
        if let Some(motion) = model.motions.get(&(node, Channel::Opacity)) {
            min_opacity = min_opacity.min(motion.value(now)[0]);
        }
    }
    assert!(
        max_tx > 100.5,
        "magnetic-fan translation should overshoot slightly: max_tx={max_tx}"
    );
    assert!(
        min_opacity >= -1e-4,
        "opacity must stay critically damped without negative overshoot: min_opacity={min_opacity}"
    );
}

#[test]
fn spinner_count_tracks_add_and_destroy_without_building() {
    use meridian_canvas::{Rect, Spinner};

    let t0 = Instant::now();
    let id = NodeId(std::num::NonZeroU32::MIN);
    let mut add = Vec::new();
    Edit::Node {
        id,
        node: NodeData::Spinner(Spinner {
            rect: Rect {
                x: 0.0,
                y: 0.0,
                width: 24.0,
                height: 24.0,
            },
            color: [1.0, 1.0, 1.0, 1.0],
        }),
    }
    .write(&mut add);

    let mut model = Model::default();
    let (_, refused) = model.apply(&add, t0, Pace::default());
    assert!(refused.is_none());
    assert!(
        model.animating(),
        "adding a spinner node must report animating before builder::built runs"
    );

    model.spinning = true;
    let mut remove = Vec::new();
    Edit::Destroy(id).write(&mut remove);
    let (_, refused) = model.apply(&remove, t0 + Duration::from_millis(50), Pace::default());
    assert!(refused.is_none());
    assert!(
        !model.animating(),
        "destroying the last spinner must clear animating without running builder::built"
    );
    assert!(!model.spinning);
}
