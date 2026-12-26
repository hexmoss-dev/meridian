use libpam_sys::{
    PAM_DELETE_CRED, PAM_ESTABLISH_CRED, PAM_REFRESH_CRED, PAM_REINITIALIZE_CRED, PAM_SILENT,
};

use super::{SetcredAction, setcred_action};

#[test]
fn setcred_action_classifies_pam_flags() {
    assert_eq!(setcred_action(PAM_DELETE_CRED), SetcredAction::Delete);
    assert_eq!(
        setcred_action(PAM_DELETE_CRED | PAM_SILENT),
        SetcredAction::Delete
    );
    assert_eq!(setcred_action(PAM_ESTABLISH_CRED), SetcredAction::Unlock);
    assert_eq!(setcred_action(PAM_REINITIALIZE_CRED), SetcredAction::Unlock);
    assert_eq!(setcred_action(PAM_REFRESH_CRED), SetcredAction::Unlock);
    assert_eq!(setcred_action(0), SetcredAction::Ignore);
    assert_eq!(setcred_action(PAM_SILENT), SetcredAction::Ignore);
}
