use super::*;

fn rect(x: i32, y: i32, w: i32, h: i32) -> Rectangle<i32, Logical> {
    Rectangle::new((x, y).into(), (w, h).into())
}

#[test]
fn a_dialog_is_centred_on_its_parent() {
    let area = Some(rect(0, 0, 1000, 800));
    let at = over_parent((200, 100).into(), rect(100, 100, 400, 300), area);
    assert_eq!(at, Point::from((200, 200)));
}

#[test]
fn a_dialog_is_centred_on_what_shows_of_its_parent() {
    let area = Some(rect(0, 0, 1000, 800));
    let at = over_parent((200, 100).into(), rect(800, 100, 400, 300), area);
    assert_eq!(at, Point::from((800, 200)));
}

#[test]
fn a_dialog_stays_inside_the_area_where_it_fits() {
    let area = Some(rect(0, 32, 1000, 768));
    let at = over_parent((300, 200).into(), rect(-50, 0, 100, 100), area);
    assert_eq!(at, Point::from((0, 32)));
    let tall = over_parent((300, 900).into(), rect(100, 100, 400, 300), area);
    assert_eq!(tall.x, 150);
    assert_eq!(tall.y, 250 - 450);
}

#[test]
fn attach_dialogs_propagates_nested_modal_chain_in_one_call() {
    use crate::outputs::tests::{MappedHarness, TestWindowSpec, headless_state_with};

    let (mut event_loop, mut state) = headless_state_with(1, (1000, 800), false);
    let (_client, ids) = MappedHarness::spawn(
        &mut state,
        &mut event_loop,
        vec![
            TestWindowSpec {
                app_id: "root",
                size: (400, 300),
                ..TestWindowSpec::default()
            },
            TestWindowSpec {
                app_id: "modal-b",
                size: (260, 200),
                parent: Some(0),
                modal: true,
                ..TestWindowSpec::default()
            },
            TestWindowSpec {
                app_id: "modal-c",
                size: (140, 100),
                parent: Some(1),
                modal: true,
                ..TestWindowSpec::default()
            },
        ],
    );
    let (root, modal_b, modal_c) = (ids[0], ids[1], ids[2]);
    // Place child modal C before its parent modal B so a single pass visits C first.
    let pos_b = state
        .shell
        .windows
        .iter()
        .position(|w| w.id == modal_b)
        .expect("B");
    let pos_c = state
        .shell
        .windows
        .iter()
        .position(|w| w.id == modal_c)
        .expect("C");
    state.shell.windows.swap(pos_b, pos_c);

    state.move_to(root, Point::from((360, 220)));
    state.attach_dialogs();

    let expected_b = state.place_over(
        state.shell.window(modal_b).expect("B"),
        state.shell.window(root).expect("A"),
    );
    let actual_b = state.shell.window(modal_b).expect("B").location;
    assert_eq!(actual_b, expected_b);

    let expected_c = state.place_over(
        state.shell.window(modal_c).expect("C"),
        state.shell.window(modal_b).expect("B"),
    );
    let actual_c = state.shell.window(modal_c).expect("C").location;
    assert_eq!(
        actual_c, expected_c,
        "nested modal C must settle over B's new location in one attach_dialogs() call"
    );
}
