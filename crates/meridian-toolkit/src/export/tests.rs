use super::*;

#[test]
fn exported_clone_shares_handle_and_formats_debug() {
    let exported = Exported::synthetic("handle-abc-123");
    let cloned = exported.clone();
    assert_eq!(exported.handle(), "handle-abc-123");
    assert_eq!(cloned.handle(), "handle-abc-123");
    assert!(Arc::ptr_eq(&exported.inner, &cloned.inner));
    let debug = format!("{exported:?}");
    assert!(debug.contains("Exported"));
    assert!(debug.contains("handle-abc-123"));
}
