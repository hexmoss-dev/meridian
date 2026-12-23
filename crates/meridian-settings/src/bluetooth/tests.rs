use meridian_toolkit::{App, Body, Context, Page as ToolkitPage, testing::AppDriver};

use super::*;

struct BluetoothHarness {
    page: Bluetooth,
    ui: Ui,
}

impl App for BluetoothHarness {
    type Message = Shown;

    fn update(&mut self, message: Self::Message) {
        if matches!(message, Shown::Refresh) {
            self.page.loaded = true;
        }
        self.page.update(&self.ui, &message);
    }

    fn body(&self, _cx: &Context) -> Body<Self::Message> {
        Body::page(ToolkitPage::new(self.page.view(&self.ui)))
    }
}

#[test]
fn unloaded_bluetooth_does_not_show_no_adapter_copy() {
    let mut app = AppDriver::new(|_| BluetoothHarness {
        page: Bluetooth {
            connection: None,
            snapshot: Rc::default(),
            loaded: false,
            shown: false,
            activated: false,
            doing: HashMap::new(),
            details: None,
            asked_visible: None,
        },
        ui: Ui::default(),
    });
    assert!(!app.shows("No Bluetooth adapter"));

    app.send(Shown::Refresh);
    assert!(app.shows("No Bluetooth adapter"));
}
