#[cfg(target_pointer_width = "64")]
#[test]
fn view_and_kind_sizes_stay_compact() {
    use std::mem::size_of;

    use super::{Kind, Layout, LookBox, View};

    let view_size = size_of::<View<()>>();
    let kind_size = size_of::<Kind<()>>();
    let look_box_size = size_of::<LookBox>();
    assert!(
        kind_size <= 40,
        "Kind<()> grew to {kind_size} bytes (expected <= 40)"
    );
    assert_eq!(
        look_box_size, 8,
        "LookBox grew to {look_box_size} bytes (expected 8)"
    );
    assert!(
        view_size <= 320,
        "View<()> grew to {view_size} bytes (expected <= 320; Layout={}, Kind={}, LookBox={})",
        size_of::<Layout>(),
        kind_size,
        look_box_size,
    );
}

mod deferred_density_tests {
    use meridian_style::{Choices, Density};

    use crate::{
        Align, Context, Widget, WidgetInput, WidgetLayout,
        surface::{Component, Surface, WindowOptions, window},
        testing::Driver,
        view::{lazy_grid, lazy_list, memo, with_style},
    };

    struct DeferredDensity(Density);

    impl Component for DeferredDensity {
        type Message = ();

        fn choices(&self, mut session: Choices) -> Choices {
            session.density = self.0;
            session
        }

        fn update(&mut self, (): ()) {}

        fn view(&self, _: &Context) -> Vec<Surface<()>> {
            let content = crate::col![
                memo(self.0, |_| {
                    crate::button("Memo")
                        .suggested()
                        .on_toolbar()
                        .align(Align::Start, Align::Start)
                        .key("memo-btn")
                        .into()
                }),
                with_style(|_| {
                    crate::button("Styled")
                        .suggested()
                        .on_toolbar()
                        .align(Align::Start, Align::Start)
                        .key("styled-btn")
                }),
                lazy_list(1, 48.0, |_| {
                    crate::button("List")
                        .suggested()
                        .on_toolbar()
                        .align(Align::Start, Align::Start)
                        .key("list-btn")
                })
                .min_size(200.0, 48.0),
                lazy_grid(1, 1, (100.0, 48.0), |_| {
                    crate::button("Grid")
                        .suggested()
                        .on_toolbar()
                        .align(Align::Start, Align::Start)
                        .key("grid-btn")
                })
                .min_size(200.0, 48.0),
                crate::button("Lazy")
                    .popover_on_press_lazy(
                        crate::Side::Bottom,
                        || {
                            crate::button("Pop")
                                .suggested()
                                .on_toolbar()
                                .align(Align::Start, Align::Start)
                                .key("lazy-popover-btn")
                        },
                        None,
                    )
                    .key("lazy-trigger"),
                crate::label("Context").context_menu(|| {
                    crate::button("Menu")
                        .suggested()
                        .on_toolbar()
                        .align(Align::Start, Align::Start)
                        .key("ctx-menu-btn")
                }),
            ];
            vec![window(
                "deferred",
                WindowOptions::default().size(300, 300),
                content,
            )]
        }
    }

    #[test]
    fn deferred_builders_inherit_active_density_in_driver() {
        for tier in [Density::Compact, Density::Comfortable] {
            let expected = tier.metrics().small_button;
            let mut driver = Driver::with_size(300.0, 300.0, |_| DeferredDensity(tier));
            driver.press_key("lazy-trigger");
            driver.open_context_menu("Context");
            for key in [
                "memo-btn",
                "styled-btn",
                "list-btn",
                "grid-btn",
                "lazy-popover-btn",
                "ctx-menu-btn",
            ] {
                let rect = driver
                    .drawn_background_of_key(key)
                    .unwrap_or_else(|| panic!("{tier:?} {key} not drawn"));
                assert!(
                    (rect.rect.height - expected).abs() < 0.01,
                    "{tier:?} {key} height {}, expected {expected}",
                    rect.rect.height
                );
            }
        }
    }

    #[test]
    fn drag_icon_closure_inherits_style_density_outside_view() {
        use meridian_style::Style;

        for tier in [Density::Compact, Density::Comfortable] {
            let style = Style::new(Choices {
                density: tier,
                ..Choices::default()
            });
            let view = crate::empty::<()>()
                .draggable_internal("text/plain", |_| crate::button("Drag").on_toolbar().into())
                .styled_in(&style);
            let handlers = view.handlers.get().expect("handlers set");
            let preview = crate::DragPreview {
                taken: false,
                action: None,
                settled: false,
                from: (0.0, 0.0),
                size: (40.0, 40.0),
                cell: None,
                fellows: Vec::new(),
                by_touch: false,
            };
            let drag_view = (handlers.carries.as_ref().expect("carries").icon)(&preview);
            let expected = tier.metrics().small_button;
            assert!((drag_view.layout.least[1] - expected).abs() < 0.01);
        }
    }
}
