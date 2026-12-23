use super::*;

#[test]
fn unknown_pam_error_keeps_code_in_log_but_omits_it_for_greeter() {
    let unknown = PamError::Unknown(99);
    assert_eq!(unknown.to_string(), "PAM failed with 99");
    assert_eq!(greeter_text(&unknown), "");
    assert_eq!(
        greeter_text(&PamError::Failed("Authentication failure".to_owned())),
        "Authentication failure"
    );
}
