use std::{cell::RefCell, rc::Rc};

use meridian_toolkit::{
    Context,
    surface::{Component, Surface},
    testing::Driver,
};

use super::*;

struct Capture {
    toasts: Rc<RefCell<Vec<String>>>,
    refreshed: Rc<RefCell<usize>>,
}

impl Component for Capture {
    type Message = Shown;
    fn update(&mut self, message: Shown) {
        match message {
            Shown::Toast(text) => self.toasts.borrow_mut().push(text),
            Shown::Network(Network::Tailscale(Message::Changed)) => {
                *self.refreshed.borrow_mut() += 1;
            }
            _ => {}
        }
    }
    fn view(&self, _: &Context) -> Vec<Surface<Shown>> {
        Vec::new()
    }
}

#[test]
fn refused_emits_toast_and_requests_refresh_on_error() {
    let toasts = Rc::new(RefCell::new(Vec::new()));
    let refreshed = Rc::new(RefCell::new(0));
    let mut driver = Driver::new({
        let toasts = Rc::clone(&toasts);
        let refreshed = Rc::clone(&refreshed);
        move |_| Capture { toasts, refreshed }
    });

    refused(Ok(()), &driver.sender());
    driver.settle();
    assert_eq!(toasts.borrow().len(), 0);
    assert_eq!(*refreshed.borrow(), 0);

    refused(
        Err(meridian_tailscale::Error::Refused {
            status: 403,
            body: "permission denied".into(),
        }),
        &driver.sender(),
    );
    driver.settle();
    assert_eq!(toasts.borrow().len(), 1);
    assert_eq!(*refreshed.borrow(), 1);
}
