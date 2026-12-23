use std::rc::Rc;

use super::{EmojiGroup, EmojiPage};

#[test]
fn picking_emoji_updates_recent_list_in_memory_without_resetting_scroll() {
    let mut page_slot = None;
    let _driver = meridian_toolkit::testing::Driver::new(|sender| {
        page_slot = Some(EmojiPage::new(sender));
        NoopComponent
    });
    let mut page = page_slot.expect("emoji page");
    let groups = Rc::new(vec![EmojiGroup {
        icon: "emoji-people-symbolic",
        name: "smileys-emotion".to_owned(),
        texts: vec!["😀".to_owned(), "🎉".to_owned()],
    }]);
    page.set_loaded(groups, vec!["😀".to_owned()]);
    page.scroll_to(1);
    let scroll_before = page.scrolled;

    assert!(page.pick("🎉"));
    assert_eq!(page.recent, vec!["🎉".to_owned(), "😀".to_owned()]);
    assert_eq!(page.list[0], "🎉");
    assert_eq!(page.list[1], "😀");
    assert_eq!(page.scrolled, scroll_before);
    assert!(
        !page.pick("🎉"),
        "re-picking the newest emoji should report unchanged"
    );
}

struct NoopComponent;

impl meridian_toolkit::surface::Component for NoopComponent {
    type Message = crate::keys::Message;
    fn update(&mut self, _: Self::Message) {}
    fn view(
        &self,
        _: &meridian_toolkit::Context,
    ) -> Vec<meridian_toolkit::surface::Surface<Self::Message>> {
        Vec::new()
    }
}
