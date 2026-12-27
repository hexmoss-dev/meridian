use wayland_protocols::xdg::shell::server::xdg_toplevel::State as XdgState;

use crate::{
    outputs::tests::{MappedHarness, TestWindowSpec, headless_state_with},
    settings::WindowRule,
};

#[test]
fn follow_window_rules_shadow_change_reconfigures_tiled_states() {
    let (mut event_loop, mut state) = headless_state_with(1, (800, 600), false);
    let (client, ids) = MappedHarness::spawn(
        &mut state,
        &mut event_loop,
        vec![TestWindowSpec {
            app_id: "org.example.Csd",
            decorated: false,
            ..TestWindowSpec::default()
        }],
    );
    let id = ids[0];
    assert!(
        state
            .shell
            .window(id)
            .expect("window")
            .toplevel()
            .expect("toplevel")
            .with_asked(|asked| asked.states.contains(XdgState::TiledTop)),
        "CSD window without shadow rule should start with TiledTop state"
    );

    let before = state.shell.desktop.window_rules.clone();
    state.shell.desktop.window_rules = vec![WindowRule {
        app_id: "org.example.Csd".to_owned(),
        shadow: Some(false),
        ..WindowRule::default()
    }];
    state.follow_window_rules(&before);

    let tiled_after = state
        .shell
        .window(id)
        .expect("window")
        .toplevel()
        .expect("toplevel")
        .with_asked(|asked| asked.states.contains(XdgState::TiledTop));
    assert!(
        !tiled_after,
        "hot-reloading rule.shadow must update xdg_toplevel Tiled states"
    );
    drop(client);
}
