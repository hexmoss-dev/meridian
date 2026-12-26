use super::{PrompterError, verify_prompter_pid};

#[test]
fn prompter_gate_rejects_sandboxed_and_lookup_error_and_accepts_unsandboxed() {
    assert!(matches!(
        verify_prompter_pid(&Ok(4242), |_| true),
        Err(PrompterError::Refused)
    ));
    assert!(matches!(
        verify_prompter_pid(
            &Err(zbus::fdo::Error::NameHasNoOwner("gone".to_owned())),
            |_| false
        ),
        Err(PrompterError::Refused)
    ));
    assert!(verify_prompter_pid(&Ok(4242), |_| false).is_ok());
    assert!(
        verify_prompter_pid(&Ok(std::process::id()), meridian_desktop::access::sandboxed).is_ok()
    );
}
