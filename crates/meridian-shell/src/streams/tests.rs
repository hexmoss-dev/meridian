use super::password_command;

#[test]
fn password_command_rejects_line_breaks_and_nul() {
    assert!(password_command("secret\nbye").is_none());
    assert!(password_command("secret\rbye").is_none());
    assert!(password_command("secret\0bye").is_none());
    assert_eq!(
        password_command("s3cr3t").as_deref().map(Vec::as_slice),
        Some(b"password s3cr3t".as_slice())
    );
}
