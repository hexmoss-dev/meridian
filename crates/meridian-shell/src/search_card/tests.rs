use meridian_toolkit::{
    Align, Context, Insets, View, Widget, WidgetLayout, column, empty, overlay,
    style::{CONTINUOUS, Choices},
    surface::{Component, Surface, WindowOptions, window},
    testing::Driver,
};

use super::{
    Message,
    results::{Hit, Opens, themed},
    view::{FIELD, ROW, ROWS_PADDING, WIDTH, card_frame, hit_row, row_radius},
};

struct CardProbe {
    choices: Choices,
    height: f32,
    include_row: bool,
}

impl Component for CardProbe {
    type Message = Message;

    fn choices(&self, _: Choices) -> Choices {
        self.choices
    }

    fn update(&mut self, _: Message) {}

    fn view(&self, cx: &Context) -> Vec<Surface<Message>> {
        let style = cx.style();
        let inside: View<Message> = if self.include_row {
            let hit = Hit {
                opens: Opens::Sum("4".to_owned()),
                title: "= 4".to_owned(),
                kind: "enter-copies-it",
                icon: themed("accessories-calculator-symbolic"),
            };
            column![
                empty().min_size(WIDTH, FIELD),
                overlay![hit_row(&hit, 0, true, row_radius(style)).key("hit-row")]
                    .min_size(WIDTH - 2.0 * ROWS_PADDING, ROW)
                    .margin(Insets::all(ROWS_PADDING)),
            ]
            .min_size(WIDTH, self.height)
            .into()
        } else {
            empty().min_size(WIDTH, self.height)
        };
        let card = card_frame(WIDTH, inside, style).align(Align::Center, Align::Start);
        vec![window("search-probe", WindowOptions::default(), card)]
    }
}

fn measured(choices: Choices, height: f32, include_row: bool) -> (f32, Option<f32>) {
    let driver = Driver::with_size(1200.0, 900.0, |_| CardProbe {
        choices,
        height,
        include_row,
    });
    let card = driver
        .drawn_background_of_key("search-card")
        .expect("search card paints background");
    let row = driver
        .drawn_background_of_key("hit-row")
        .map(|rect| rect.radii[0]);
    (card.radii[0], row)
}

#[test]
fn search_card_keeps_consistent_corner_radius_when_empty_or_populated() {
    for simple_corners in [false, true] {
        let divisor = if simple_corners { 1.0 } else { CONTINUOUS };
        for corner_scale in [0.0, 0.5, 1.0, 1.5, 2.0] {
            let choices = Choices {
                corner_scale,
                simple_corners,
                ..Choices::default()
            };
            let (empty_radius, _) = measured(choices, FIELD, false);
            let (populated_radius, row_radius) =
                measured(choices, FIELD + 1.0 + ROW + 2.0 * ROWS_PADDING, true);
            let (browse_radius, _) = measured(choices, (WIDTH * 0.75).round(), false);

            assert!(
                (empty_radius - populated_radius).abs() < 1e-4,
                "scale={corner_scale} simple={simple_corners}: empty={empty_radius} populated={populated_radius}"
            );
            assert!(
                (empty_radius - browse_radius).abs() < 1e-4,
                "scale={corner_scale} simple={simple_corners}: empty={empty_radius} browse={browse_radius}"
            );

            let row_radius = row_radius.expect("selected hit row paints background");
            let expected_row = (populated_radius - ROWS_PADDING / divisor).max(0.0);
            assert!(
                (row_radius - expected_row).abs() < 1e-4,
                "scale={corner_scale} simple={simple_corners}: outer={populated_radius} row={row_radius} expected_row={expected_row}"
            );
        }
    }
}
