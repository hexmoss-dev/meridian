use std::rc::Rc;

use crate::{
    WidgetLayout,
    app::Surface,
    view::{Sink, View},
};

use super::{AppWindowMessage, RelocatedPart, body::TakenBack};

pub(super) enum Dispatch<M> {
    Tell(Rc<dyn Fn(AppWindowMessage) -> M>),
    Run(Rc<dyn Fn(AppWindowMessage)>),
}

impl<M> Clone for Dispatch<M> {
    fn clone(&self) -> Self {
        match self {
            Self::Tell(told) => Self::Tell(Rc::clone(told)),
            Self::Run(run) => Self::Run(Rc::clone(run)),
        }
    }
}

impl<M: 'static> Dispatch<M> {
    pub(super) fn sink(&self, message: AppWindowMessage) -> Sink<M> {
        match self {
            Self::Tell(told) => Sink::Tell(told(message)),
            Self::Run(run) => {
                let run = Rc::clone(run);
                Sink::Run(Rc::new(move || run(message.clone())))
            }
        }
    }

    pub(super) fn attach_overflow(&self, mut view: View<M>, title: String) -> View<M> {
        match self {
            Self::Tell(told) => {
                let told = Rc::clone(told);
                view.on_overflow(move |left| {
                    told(AppWindowMessage::ActionsLeftOut(title.clone(), left))
                })
            }
            Self::Run(run) => {
                let run = Rc::clone(run);
                view.run_mut().left_out = Some(Rc::new(move |left| {
                    run(AppWindowMessage::ActionsLeftOut(title.clone(), left));
                }));
                view
            }
        }
    }

    pub(super) fn attach_sized(&self, mut view: View<M>) -> View<M> {
        match self {
            Self::Tell(told) => {
                let told = Rc::clone(told);
                view.on_sized(move |width, height| told(AppWindowMessage::Sized(width, height)))
            }
            Self::Run(run) => {
                let run = Rc::clone(run);
                view.run_mut().sized = Some(Rc::new(move |width, height| {
                    run(AppWindowMessage::Sized(width, height));
                }));
                view
            }
        }
    }

    pub(super) fn attach_toolbar_size(&self, mut view: View<M>, title: String) -> View<M> {
        match self {
            Self::Tell(told) => {
                let told = Rc::clone(told);
                view.on_sized(move |_, height| {
                    told(AppWindowMessage::ToolbarSized(title.clone(), height))
                })
            }
            Self::Run(run) => {
                let run = Rc::clone(run);
                view.run_mut().sized = Some(Rc::new(move |_, height| {
                    run(AppWindowMessage::ToolbarSized(title.clone(), height));
                }));
                view
            }
        }
    }

    pub(super) fn attach_bottom_bar_size(&self, mut view: View<M>, title: String) -> View<M> {
        match self {
            Self::Tell(told) => {
                let told = Rc::clone(told);
                view.on_sized(move |_, height| {
                    told(AppWindowMessage::BottomBarSized(title.clone(), height))
                })
            }
            Self::Run(run) => {
                let run = Rc::clone(run);
                view.run_mut().sized = Some(Rc::new(move |_, height| {
                    run(AppWindowMessage::BottomBarSized(title.clone(), height));
                }));
                view
            }
        }
    }

    pub(super) fn attach_relocated_size(
        &self,
        mut view: View<M>,
        title: String,
        part: RelocatedPart,
    ) -> View<M> {
        match self {
            Self::Tell(told) => {
                let told = Rc::clone(told);
                view.on_sized(move |width, _| {
                    told(AppWindowMessage::RelocatedSized(title.clone(), part, width))
                })
            }
            Self::Run(run) => {
                let run = Rc::clone(run);
                view.run_mut().sized = Some(Rc::new(move |width, _| {
                    run(AppWindowMessage::RelocatedSized(title.clone(), part, width));
                }));
                view
            }
        }
    }

    pub(super) fn attach_middle_fit(&self, mut view: View<M>, title: String) -> View<M> {
        match self {
            Self::Tell(told) => {
                let told = Rc::clone(told);
                view.handlers_mut().middle_fit = Some(Rc::new(move |available, natural| {
                    told(AppWindowMessage::ToolbarMiddleFit(
                        title.clone(),
                        available,
                        natural,
                    ))
                }));
                view
            }
            Self::Run(run) => {
                let run = Rc::clone(run);
                view.run_mut().middle_fit = Some(Rc::new(move |available, natural| {
                    run(AppWindowMessage::ToolbarMiddleFit(
                        title.clone(),
                        available,
                        natural,
                    ));
                }));
                view
            }
        }
    }

    pub(super) fn attach_scrolled_past_top(&self, mut view: View<M>, title: String) -> View<M> {
        match self {
            Self::Tell(told) => {
                let told = Rc::clone(told);
                view.handlers_mut().scrolled_past_top = Some(Rc::new(move |past_top| {
                    told(AppWindowMessage::PageScrolled(title.clone(), past_top))
                }));
                view
            }
            Self::Run(run) => {
                let run = Rc::clone(run);
                view.run_mut().scrolled_past_top = Some(Rc::new(move |past_top| {
                    run(AppWindowMessage::PageScrolled(title.clone(), past_top));
                }));
                view
            }
        }
    }
}

pub(super) fn bind_window_surface<M: 'static>(
    window: Surface<M>,
    close: Sink<M>,
    told: Dispatch<M>,
    taken_back: Option<TakenBack<M>>,
) -> Surface<M> {
    let window = match close {
        Sink::Tell(close) => window.on_close(close),
        Sink::Run(close) => window.on_close_run(close),
    };
    let window = match told {
        Dispatch::Tell(told) => {
            let state = Rc::clone(&told);
            let bounds = Rc::clone(&told);
            let output = Rc::clone(&told);
            let active = Rc::clone(&told);
            window
                .on_window_state(move |changed| state(AppWindowMessage::State(changed)))
                .on_window_bounds(move |changed| bounds(AppWindowMessage::Bounds(changed)))
                .on_output_info(move |info| output(AppWindowMessage::Output(info)))
                .on_app_menu_active(move |on| active(AppWindowMessage::GlobalMenuActive(on)))
                .on_scale(move |scale| told(AppWindowMessage::Scale(scale)))
        }
        Dispatch::Run(run) => {
            let state = Rc::clone(&run);
            let bounds = Rc::clone(&run);
            let output = Rc::clone(&run);
            let active = Rc::clone(&run);
            window
                .on_window_state_run(move |changed| state(AppWindowMessage::State(changed)))
                .on_window_bounds_run(move |changed| bounds(AppWindowMessage::Bounds(changed)))
                .on_output_info_run(move |info| output(AppWindowMessage::Output(info)))
                .on_app_menu_active_run(move |on| active(AppWindowMessage::GlobalMenuActive(on)))
                .on_scale_run(move |scale| run(AppWindowMessage::Scale(scale)))
        }
    };
    match taken_back {
        Some(taken_back) => window.keeps_shortcuts(move |held| taken_back(held)),
        None => window,
    }
}
