use super::is_prompt_program;

#[test]
fn a_prompt_matches_full_executable_name_and_rejects_comm_prefix() {
    assert!(is_prompt_program("meridian-polkit-agent"));
    assert!(!is_prompt_program("meridian-polkit"));
    assert!(!is_prompt_program("meridian-polki"));
    assert!(!is_prompt_program("meridian-shell"));
}

#[test]
fn sandboxed_client_is_never_a_prompt() {
    use std::{os::unix::net::UnixStream, sync::Arc};

    use crate::{control::Sandbox, outputs::tests::headless_state_with, state::ClientState};

    let (_event_loop, mut state) = headless_state_with(1, (800, 600), false);
    let (server_sandboxed, _peer_sandboxed) = UnixStream::pair().expect("socket pair");
    let sandboxed = state
        .display
        .insert_client(
            server_sandboxed,
            Arc::new(ClientState {
                sandbox: Some(Sandbox {
                    engine: Some("flatpak".to_owned()),
                    app_id: Some("org.example.FakePrompt".to_owned()),
                    instance_id: Some("1".to_owned()),
                }),
                ..ClientState::default()
            }),
        )
        .expect("insert sandboxed client");
    assert!(
        !state.is_prompt_with(&sandboxed, |_| Some("meridian-polkit-agent".to_owned())),
        "sandboxed clients must never qualify as capture-blacking prompts"
    );

    let (server_host, _peer_host) = UnixStream::pair().expect("socket pair");
    let unsandboxed = state
        .display
        .insert_client(server_host, Arc::new(ClientState::default()))
        .expect("insert unsandboxed client");
    assert!(state.is_prompt_with(&unsandboxed, |_| Some("meridian-polkit-agent".to_owned())));
}
