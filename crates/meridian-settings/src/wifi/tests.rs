use meridian_services::nm::{WifiSecurity, join_settings};
use meridian_toolkit::{App, Body, Context, Page as ToolkitPage, testing::AppDriver};

use super::*;
use crate::bus::get;

struct WifiHarness {
    page: Wifi,
    ui: Ui,
}

impl App for WifiHarness {
    type Message = Shown;

    fn update(&mut self, message: Self::Message) {
        self.page.update(&self.ui, &message);
    }

    fn body(&self, _cx: &Context) -> Body<Self::Message> {
        Body::page(ToolkitPage::new(self.page.view(&self.ui)))
    }
}

#[test]
fn unloaded_wifi_does_not_show_no_adapter_copy() {
    let nm = Nm::unloaded();
    let handle = Rc::clone(&nm);
    let mut app = AppDriver::new(move |sender| WifiHarness {
        page: Wifi {
            sender,
            nm: Rc::clone(&nm),
            details: None,
            shown: false,
            hidden: None,
        },
        ui: Ui::default(),
    });
    assert!(!app.shows("No Wi-Fi adapter"));

    handle.loaded.set(true);
    app.send(Shown::Refresh);
    assert!(app.shows("No Wi-Fi adapter"));
}

#[test]
fn join_settings_selects_sae_for_wpa3_only_aps() {
    let password = Secret::from("correct horse".to_owned());

    let sae = join_settings(WifiSecurity::Sae, Some(password.as_str()));
    let security = &sae["802-11-wireless-security"];
    assert_eq!(get::<String>(security, "key-mgmt").as_deref(), Some("sae"));
    assert_eq!(
        get::<String>(security, "psk").as_deref(),
        Some("correct horse")
    );

    let psk = join_settings(WifiSecurity::Psk, Some(password.as_str()));
    let security = &psk["802-11-wireless-security"];
    assert_eq!(
        get::<String>(security, "key-mgmt").as_deref(),
        Some("wpa-psk")
    );

    assert_eq!(join_settings(WifiSecurity::Open, None), HashMap::default());
}
