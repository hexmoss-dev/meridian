use super::*;

#[test]
fn attempt_consumes_password_only_once() {
    let password = Zeroizing::new("secret".to_owned());
    let mut messages = Vec::new();
    let mut attempt = Attempt {
        user: "ada",
        password: Some(password),
        messages: &mut messages,
    };

    assert_eq!(
        attempt
            .ask("Password:", true)
            .as_deref()
            .map(String::as_str),
        Some("secret")
    );
    assert_eq!(
        attempt.ask("Verification code:", true),
        None,
        "password must not be replayed into a second secret prompt"
    );
    assert_eq!(
        attempt
            .ask("Username:", false)
            .as_deref()
            .map(String::as_str),
        Some("ada")
    );
}
