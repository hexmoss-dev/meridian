use super::*;

fn editing_with_moving(layout: Vec<(String, Size)>) -> Editing {
    Editing {
        on: true,
        moving: Some(Moving {
            id: "wifi".to_owned(),
            from: Placed::default(),
            by: (40.0, 0.0),
            at: (40.0, 0.0),
            layout,
            turning: None,
            gliding: false,
        }),
        ..Editing::default()
    }
}

#[test]
fn refused_drag_discards_in_progress_layout_without_persisting() {
    let moved_layout = vec![
        ("bluetooth".to_owned(), Size::Small),
        ("wifi".to_owned(), Size::Small),
    ];

    let mut refused = editing_with_moving(moved_layout.clone());
    assert_eq!(
        refused.finish_drag(DragPhase::Refused),
        None,
        "a refused control-center tile drag must discard its uncommitted layout"
    );
    assert!(refused.moving.is_none());

    let mut ended = editing_with_moving(moved_layout.clone());
    assert_eq!(ended.finish_drag(DragPhase::Ended), Some(moved_layout));
    assert!(ended.moving.is_none());
}

#[test]
fn edit_tile_overlay_exposes_control_title_as_accessible_button_name() {
    use meridian_toolkit::{
        Context, Role,
        surface::{Component, Surface, WindowOptions, window},
        testing::Driver,
    };

    struct OverlayProbe {
        control: &'static Control,
        stepped: Vec<String>,
    }

    impl Component for OverlayProbe {
        type Message = Message;

        fn update(&mut self, message: Message) {
            if let Message::Center(Event::Step(id)) = message {
                self.stepped.push(id);
            }
        }

        fn view(&self, _cx: &Context) -> Vec<Surface<Message>> {
            vec![window(
                "edit-tile",
                WindowOptions::default(),
                edit_tile_overlay(self.control),
            )]
        }
    }

    let control = &super::super::controls::CONTROLS[2];
    let expected_name = control.title();
    let expected_id = control.id.as_ref().to_owned();
    let mut driver = Driver::with_size(200.0, 120.0, |_| OverlayProbe {
        control,
        stepped: Vec::new(),
    });
    assert!(driver.shows(&expected_name));
    driver.press_as(Role::Button, &expected_name);
    assert_eq!(
        driver.with(|probe| probe.stepped.clone()),
        vec![expected_id]
    );
}
