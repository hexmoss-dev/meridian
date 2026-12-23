use meridian_toolkit::{
    Align, Context, Placed, View, WidgetLayout,
    surface::{Component, Surface, WindowOptions, window},
    testing::Driver,
};

use super::*;

#[test]
fn tile_keeps_slot_size_and_guide_square_squircle_geometry() {
    #[derive(Clone)]
    enum Msg {
        Placed(Placed),
    }
    struct Probe(Option<Placed>);
    impl Component for Probe {
        type Message = Msg;
        fn update(&mut self, Msg::Placed(placed): Msg) {
            self.0 = Some(placed);
        }
        fn view(&self, _: &Context) -> Vec<Surface<Msg>> {
            let choice = Choice {
                graphs: true,
                labels: false,
                resources: vec![Resource::Cpu, Resource::Memory],
            };
            let view: View<Msg> = tile(&choice, &VecDeque::new(), 64.0)
                .align(Align::Start, Align::Start)
                .on_placed(Msg::Placed);
            vec![window("monitor-tile", WindowOptions::default(), view)]
        }
    }

    let driver = Driver::with_size(200.0, 200.0, |_| Probe(None));
    let placed = driver.with(|probe| probe.0).expect("monitor tile laid out");
    assert!((placed.width - 64.0).abs() < 0.01 && (placed.height - 64.0).abs() < 0.01);
    for size in [32.0_f32, 48.0, 64.0, 96.0] {
        let inner = (size * TILE_RATIO).round();
        assert_eq!(inner, (size * (52.0 / 64.0)).round());
        assert!(meridian_toolkit::style::control_radius(inner) < inner / 2.0 - 0.01);
    }
}
