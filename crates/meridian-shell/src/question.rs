//! The shell's questions, such as whether to restart: a card in the middle
//! of the display the pointer is on, over the screen dimmed, on a layer of
//! its own that keeps the keyboard until the question is answered. Escape,
//! Cancel or a click beside the card leaves it unanswered. The card is there
//! at once, and fades out as one with what it asks.

use meridian_locale::tr;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use meridian_toolkit::{
    Align, Context, Display, Font, Insets, Keysym, Secret, Sender, Spring, View, Widget,
    WidgetAccess, WidgetInput, WidgetLayout, WidgetLook, WidgetMotion, button, column, entry, icon,
    label, overlay, paint, password_entry, row,
    style::{Choices, Tier},
    surface::{
        Anchor, Component, KeyboardInteractivity, Layer, LayerOptions, Running, Surface,
        WidgetMaterial, layer,
    },
};

use crate::session;

const RADIUS: f32 = 18.0;
const PADDING: f32 = 24.0;
const WIDTH: f32 = 300.0;
const ROOM_AROUND: f32 = 16.0;
const DIMMED: f32 = 0.3;
const HEADING_FONT: Font = Font::HEADING.size(13.2);
const FIELD_HEIGHT: f32 = 36.0;
const FIELD_SIDES: f32 = 12.0;
/// Between the buttons on a card.
pub const SPACING: f32 = 12.0;

/// What answering does, which the answer's button shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Suggested,
    Destructive,
}

/// What is typed under a question's body, if anything; the field takes the
/// focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Typed {
    Nothing,
    Text,
    /// Digits, no more than this many.
    Digits(usize),
    /// Digits kept from view as a password is, no more than this many.
    Pin(usize),
    Password,
}

pub struct Question {
    pub heading: String,
    pub body: String,
    /// The button that answers it, with a mnemonic.
    pub answer: String,
    pub kind: Answer,
    /// Whether pressing Enter confirms the dialog.
    pub answer_by_default: bool,
    pub typed: Typed,
}

/// One action button on a [`ChoiceQuestion`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub label: String,
    pub kind: Answer,
    pub by_default: bool,
}

/// A modal question with a custom cancel label and multiple action buttons.
pub struct ChoiceQuestion {
    pub heading: String,
    pub body: String,
    pub cancel: String,
    pub choices: Vec<Choice>,
}

/// A question asked, which can be taken away before it is answered.
#[derive(Clone)]
pub struct Asked(Rc<Taken>);

enum AnswerHandler {
    Once(Box<dyn FnOnce(Secret)>),
    UntilDone(Rc<dyn Fn(Secret, Asked)>),
    Choose(Box<dyn FnOnce(usize)>),
}

struct Taken {
    id: u64,
    sender: Sender<Message>,
    answered: RefCell<Option<AnswerHandler>>,
    left: RefCell<Option<Box<dyn FnOnce()>>>,
    away: Cell<bool>,
}

impl Asked {
    /// Takes the question away unanswered, as if it were left.
    pub fn dismiss(&self) {
        self.0.away.set(true);
        self.0.sender.send(Message::Leave(self.clone()));
    }

    /// Keeps a retryable question open, clears its typed input, refocuses the
    /// field, and displays `error` inline.
    pub fn reject(&self, error: impl Into<String>) {
        self.0
            .sender
            .send(Message::Reject(self.clone(), error.into()));
    }

    /// Closes a retryable question once its action succeeds without invoking
    /// the cancel callback.
    pub fn finish(&self) {
        self.0.away.set(true);
        self.0.sender.send(Message::Finish(self.clone()));
    }
}

/// Where the shell's questions are asked.
pub struct Questions {
    app: Running<Cards>,
    asked: Cell<u64>,
}

impl Questions {
    pub fn new(display: &Display) -> Self {
        Self {
            app: Running::new(display, Cards::new),
            asked: Cell::new(0),
        }
    }
    fn present(
        &self,
        kind: CardKind,
        handler: AnswerHandler,
        left: impl FnOnce() + 'static,
    ) -> Asked {
        let id = self.asked.get() + 1;
        self.asked.set(id);
        let sender = self.app.sender();
        let asked = Asked(Rc::new(Taken {
            id,
            sender: sender.clone(),
            answered: RefCell::new(Some(handler)),
            left: RefCell::new(Some(Box::new(left))),
            away: Cell::new(false),
        }));
        let shown = asked.clone();
        meridian_loop::spawn(async move {
            let output = session::pointer_output().await.ok();
            sender.send(Message::Ask(shown, kind, output));
        });
        asked
    }
}

impl Question {
    /// Shows it on the display the pointer is on; `answered` runs once it
    /// is answered, with what was typed on it, never when it is left.
    pub fn ask(self, questions: &Questions, answered: impl FnOnce(Secret) + 'static) -> Asked {
        self.ask_or_leave(questions, answered, || ())
    }

    /// As [`Question::ask`]; `left` runs once it is left unanswered or
    /// dismissed.
    pub fn ask_or_leave(
        self,
        questions: &Questions,
        answered: impl FnOnce(Secret) + 'static,
        left: impl FnOnce() + 'static,
    ) -> Asked {
        questions.present(
            CardKind::Prompt(Rc::new(self)),
            AnswerHandler::Once(Box::new(answered)),
            left,
        )
    }

    /// Shows a card that stays open across submissions until the caller calls
    /// [`Asked::finish`] or [`Asked::dismiss`], and supports inline retry errors
    /// via [`Asked::reject`].
    pub fn ask_until_done(
        self,
        questions: &Questions,
        submit: impl Fn(Secret, Asked) + 'static,
        left: impl FnOnce() + 'static,
    ) -> Asked {
        questions.present(
            CardKind::Prompt(Rc::new(self)),
            AnswerHandler::UntilDone(Rc::new(submit)),
            left,
        )
    }
}

impl ChoiceQuestion {
    /// Shows a multi-action question card; `chosen` runs with the selected
    /// choice index, or `left` runs when canceled or dismissed.
    pub fn ask_or_leave(
        self,
        questions: &Questions,
        chosen: impl FnOnce(usize) + 'static,
        left: impl FnOnce() + 'static,
    ) -> Asked {
        questions.present(
            CardKind::Choices(Rc::new(self)),
            AnswerHandler::Choose(Box::new(chosen)),
            left,
        )
    }
}

#[derive(Clone)]
enum CardKind {
    Prompt(Rc<Question>),
    Choices(Rc<ChoiceQuestion>),
}

#[derive(Clone)]
enum Message {
    Ask(Asked, CardKind, Option<String>),
    Typed(u64, Secret),
    Revealed(u64),
    Answer(Asked),
    Choose(Asked, usize),
    Reject(Asked, String),
    Finish(Asked),
    Leave(Asked),
    Kept,
}

struct Card {
    asked: Asked,
    kind: CardKind,
    output: Option<String>,
    text: Secret,
    revealed: bool,
    persistent: bool,
    busy: bool,
    error: Option<String>,
    refusals: u32,
}

struct Cards {
    sender: Sender<Message>,
    shown: Vec<Card>,
}

impl Cards {
    fn new(sender: Sender<Message>) -> Self {
        Self {
            sender,
            shown: Vec::new(),
        }
    }

    fn card(&mut self, id: u64) -> Option<&mut Card> {
        self.shown.iter_mut().find(|card| card.asked.0.id == id)
    }

    fn take(&mut self, id: u64) -> Option<Card> {
        let at = self.shown.iter().position(|card| card.asked.0.id == id)?;
        Some(self.shown.remove(at))
    }

    fn answer(&mut self, asked: Asked) {
        let id = asked.0.id;
        let is_persistent = self.card(id).is_some_and(|card| card.persistent);
        if is_persistent {
            let Some(card) = self.card(id) else {
                return;
            };
            let typed = matches!(
                &card.kind,
                CardKind::Prompt(question) if question.typed != Typed::Nothing
            );
            if card.busy || (typed && card.text.is_empty()) {
                return;
            }
            let text = Secret::from(card.text.as_str());
            card.busy = true;
            card.error = None;
            let submit = match asked.0.answered.borrow().as_ref() {
                Some(AnswerHandler::UntilDone(submit)) => Some(Rc::clone(submit)),
                _ => None,
            };
            if let Some(submit) = submit {
                submit(text, asked);
            }
            return;
        }
        if let Some(card) = self.take(id) {
            asked.0.left.take();
            if let Some(AnswerHandler::Once(answered)) = asked.0.answered.take() {
                answered(card.text);
            }
        }
    }

    fn choose(&mut self, asked: &Asked, index: usize) {
        if self.take(asked.0.id).is_some() {
            asked.0.left.take();
            if let Some(AnswerHandler::Choose(chosen)) = asked.0.answered.take() {
                chosen(index);
            }
        }
    }

    fn ask(&mut self, asked: Asked, kind: CardKind, output: Option<String>) {
        if asked.0.away.get() {
            return;
        }
        let persistent = matches!(
            asked.0.answered.borrow().as_ref(),
            Some(AnswerHandler::UntilDone(_))
        );
        self.shown.push(Card {
            asked,
            kind,
            output,
            text: Secret::default(),
            revealed: false,
            persistent,
            busy: false,
            error: None,
            refusals: 0,
        });
    }

    fn typed(&mut self, id: u64, text: Secret) {
        let Some(card) = self.card(id) else {
            return;
        };
        if !text.is_empty() {
            card.error = None;
        }
        let CardKind::Prompt(question) = &card.kind else {
            return;
        };
        card.text = match question.typed {
            Typed::Digits(most) | Typed::Pin(most) if text.as_str().chars().count() > most => {
                Secret::from(text.as_str().chars().take(most).collect::<String>())
            }
            _ => text,
        };
    }

    fn reject(&mut self, asked: &Asked, error: String) {
        let Some(card) = self.card(asked.0.id) else {
            return;
        };
        card.busy = false;
        card.error = Some(error);
        card.refusals = card.refusals.saturating_add(1);
        card.text = Secret::default();
        self.sender.focus(("entry", asked.0.id));
    }

    fn finish(&mut self, asked: &Asked) {
        self.take(asked.0.id);
        asked.0.answered.take();
        asked.0.left.take();
    }

    fn leave(&mut self, asked: &Asked) {
        if !asked.0.away.get() && self.card(asked.0.id).is_some_and(|card| card.busy) {
            return;
        }
        self.take(asked.0.id);
        asked.0.answered.take();
        if let Some(left) = asked.0.left.take() {
            left();
        }
    }
}

impl Component for Cards {
    type Message = Message;

    fn choices(&self, session: Choices) -> Choices {
        session.for_shell()
    }

    fn update(&mut self, message: Message) {
        match message {
            Message::Ask(asked, question, output) => self.ask(asked, question, output),
            Message::Typed(id, text) => self.typed(id, text),
            Message::Revealed(id) => {
                if let Some(card) = self.card(id) {
                    card.revealed = !card.revealed;
                }
            }
            Message::Answer(asked) => self.answer(asked),
            Message::Choose(asked, index) => self.choose(&asked, index),
            Message::Reject(asked, error) => self.reject(&asked, error),
            Message::Finish(asked) => self.finish(&asked),
            // Left before it shows, it is left all the same.
            Message::Leave(asked) => self.leave(&asked),
            Message::Kept => {}
        }
    }

    fn view(&self, _: &Context) -> Vec<Surface<Message>> {
        self.shown.iter().map(Card::view).collect()
    }
}

/// `content` on a card in the middle of the screen, which is dimmed around
/// it: a press on the card does `kept`, and one beside it `left`.
fn dimmed_card<M: Clone + 'static>(content: View<M>, refusals: u32, kept: M, left: M) -> View<M> {
    let widest = WIDTH + 2.0 * PADDING;
    let card = overlay![content.margin(Insets::all(PADDING))]
        .radius(RADIUS)
        .part(Tier::Dialog)
        .refused(refusals)
        .on_press(kept)
        .clamp(widest, widest)
        .align(Align::Fill, Align::Center)
        .margin(Insets::all(ROOM_AROUND));
    overlay![card]
        .background([0.0, 0.0, 0.0, DIMMED])
        .on_press(left)
        .into()
}

fn mnemonic(label: &str) -> (String, Option<char>) {
    let mut shown = String::with_capacity(label.len());
    let mut key = None;
    let mut chars = label.chars();
    while let Some(char) = chars.next() {
        match char {
            '_' => match chars.next() {
                Some('_') => shown.push('_'),
                Some(next) => {
                    key.get_or_insert(next.to_lowercase().next().unwrap_or(next));
                    shown.push(next);
                }
                None => {}
            },
            char => shown.push(char),
        }
    }
    (shown, key)
}

fn heading_and_body(heading: &str, body: &str) -> Vec<View<Message>> {
    vec![
        label(heading.to_owned())
            .font(HEADING_FONT)
            .centered()
            .max_text_width(WIDTH)
            .key("heading")
            .into(),
        label(body.to_owned())
            .font(Font::BODY)
            .centered()
            .max_text_width(WIDTH)
            .margin(Insets {
                top: 8.0,
                bottom: 20.0,
                ..Insets::default()
            })
            .key("body")
            .into(),
    ]
}

impl Card {
    fn can_submit(&self, question: &Question) -> bool {
        if self.busy {
            return false;
        }
        if self.persistent && question.typed != Typed::Nothing {
            return !self.text.is_empty();
        }
        true
    }

    fn view(&self) -> Surface<Message> {
        let dimmed = match &self.kind {
            CardKind::Prompt(question) => self.view_prompt(question),
            CardKind::Choices(question) => self.view_choices(question),
        };
        let mut options = LayerOptions::new()
            .layer(Layer::Overlay)
            .anchor(Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right)
            .exclusive_zone(-1)
            .keyboard(KeyboardInteractivity::Exclusive)
            .namespace("question");
        options.output.clone_from(&self.output);
        layer(self.asked.0.id, options, dimmed).fading_out(Spring::SWIFT)
    }

    fn view_prompt(&self, question: &Question) -> View<Message> {
        let asked = &self.asked;
        let (cancel_text, cancel_key) = mnemonic(&tr!("cancel-2"));
        let (answer_text, answer_key) = mnemonic(&question.answer);
        let typing = question.typed != Typed::Nothing;
        let by_default = if question.answer_by_default {
            Message::Answer(asked.clone())
        } else if self.busy {
            Message::Kept
        } else {
            Message::Leave(asked.clone())
        };
        let buttons = self.buttons_view(question, cancel_text, answer_text, typing);
        let content = self.content_view(question, typing, by_default, buttons);
        let (leave, answer) = (asked.clone(), asked.clone());
        let busy = self.busy;
        let outside = if busy {
            Message::Kept
        } else {
            Message::Leave(asked.clone())
        };
        dimmed_card(content, self.refusals, Message::Kept, outside).on_key(move |keystroke| {
            if !keystroke.pressed || busy {
                return None;
            }
            if keystroke.keysym == Keysym::Escape {
                return Some(Message::Leave(leave.clone()));
            }
            if !keystroke.modifiers.alt {
                return None;
            }
            let typed = keystroke.text.to_lowercase().chars().next();
            if typed.is_some() && typed == answer_key {
                Some(Message::Answer(answer.clone()))
            } else if typed.is_some() && typed == cancel_key {
                Some(Message::Leave(leave.clone()))
            } else {
                None
            }
        })
    }

    fn view_choices(&self, question: &ChoiceQuestion) -> View<Message> {
        let asked = &self.asked;
        let (cancel_text, cancel_key) = mnemonic(&question.cancel);
        let parsed: Vec<(String, Option<char>, &Choice)> = question
            .choices
            .iter()
            .map(|choice| {
                let (text, key) = mnemonic(&choice.label);
                (text, key, choice)
            })
            .collect();
        let mut content = heading_and_body(&question.heading, &question.body);
        content.push(self.choice_buttons_view(&parsed, cancel_text));
        let hotkeys: Vec<(usize, char)> = parsed
            .iter()
            .enumerate()
            .filter_map(|(index, (_, key, _))| key.map(|ch| (index, ch)))
            .collect();
        let (leave, choose) = (asked.clone(), asked.clone());
        dimmed_card(
            column(content).into(),
            self.refusals,
            Message::Kept,
            Message::Leave(asked.clone()),
        )
        .on_key(move |keystroke| {
            if !keystroke.pressed {
                return None;
            }
            if keystroke.keysym == Keysym::Escape {
                return Some(Message::Leave(leave.clone()));
            }
            if !keystroke.modifiers.alt {
                return None;
            }
            let typed = keystroke.text.to_lowercase().chars().next()?;
            if let Some((index, _)) = hotkeys.iter().find(|&&(_, ch)| ch == typed) {
                Some(Message::Choose(choose.clone(), *index))
            } else if cancel_key == Some(typed) {
                Some(Message::Leave(leave.clone()))
            } else {
                None
            }
        })
    }

    fn choice_buttons_view(
        &self,
        parsed: &[(String, Option<char>, &Choice)],
        cancel_text: String,
    ) -> View<Message> {
        let asked = &self.asked;
        let any_default = parsed.iter().any(|(_, _, choice)| choice.by_default);
        let mut buttons: Vec<View<Message>> = parsed
            .iter()
            .enumerate()
            .map(|(index, (text, _, choice))| {
                let btn = button(text.clone())
                    .large()
                    .on_glass()
                    .expand_width()
                    .on_press(Message::Choose(asked.clone(), index))
                    .key(("choice", index));
                let btn = match choice.kind {
                    Answer::Suggested => btn.suggested(),
                    Answer::Destructive => btn.destructive(),
                };
                if choice.by_default {
                    btn.autofocus().into()
                } else {
                    btn.into()
                }
            })
            .collect();
        let cancel = button(cancel_text)
            .large()
            .on_glass()
            .expand_width()
            .on_press(Message::Leave(asked.clone()))
            .key("cancel");
        buttons.push(if any_default {
            cancel.into()
        } else {
            cancel.autofocus().into()
        });
        column(buttons).spacing(8.0).key("buttons").into()
    }

    fn buttons_view(
        &self,
        question: &Question,
        cancel_text: String,
        answer_text: String,
        typing: bool,
    ) -> View<Message> {
        let asked = &self.asked;
        let cancel = button(cancel_text)
            .large()
            .on_glass()
            .enabled(!self.busy)
            .on_press(Message::Leave(asked.clone()))
            .key("cancel");
        let answer = button(answer_text)
            .large()
            .on_glass()
            .enabled(self.can_submit(question))
            .on_press(Message::Answer(asked.clone()))
            .key("answer");
        let answer = match question.kind {
            Answer::Suggested => answer.suggested(),
            Answer::Destructive => answer.destructive(),
        };
        let (cancel, answer) = match (typing, question.answer_by_default) {
            (false, true) => (cancel, answer.autofocus()),
            (false, false) => (cancel.autofocus(), answer),
            (true, _) => (cancel, answer),
        };
        row![cancel, answer]
            .homogeneous()
            .spacing(SPACING)
            .key("buttons")
            .into()
    }

    fn content_view(
        &self,
        question: &Question,
        typing: bool,
        by_default: Message,
        buttons: View<Message>,
    ) -> View<Message> {
        let mut content = heading_and_body(&question.heading, &question.body);
        if typing {
            content.push(self.field(question, by_default).key("field"));
        }
        if let Some(error) = &self.error {
            content.push(
                label(error.clone())
                    .font(Font::BODY)
                    .foreground(paint::ERROR_TEXT)
                    .centered()
                    .max_text_width(WIDTH)
                    .margin(Insets {
                        bottom: 16.0,
                        ..Insets::default()
                    })
                    .key("error")
                    .into(),
            );
        }
        content.push(buttons);
        column(content).into()
    }

    fn field(&self, question: &Question, entered: Message) -> View<Message> {
        let id = self.asked.0.id;
        let typed = match question.typed {
            Typed::Password => password_entry(&self.text).show_password(self.revealed),
            Typed::Pin(_) => password_entry(&self.text)
                .show_password(self.revealed)
                .numeric(),
            Typed::Digits(_) => entry(self.text.as_str()).numeric(),
            Typed::Text | Typed::Nothing => entry(self.text.as_str()),
        }
        .enabled(!self.busy)
        .on_password_input(move |text| Message::Typed(id, text))
        .on_submit(entered)
        .autofocus()
        .align(Align::Fill, Align::Center)
        .expand_width()
        .key(("entry", id));
        // It takes no focus, so that the typing stays with the field.
        let peek = matches!(question.typed, Typed::Password | Typed::Pin(_)).then(|| {
            icon(
                if self.revealed {
                    "view-conceal-symbolic"
                } else {
                    "view-reveal-symbolic"
                },
                16.0,
            )
            .align(Align::Center, Align::Center)
            .accessible_name(tr!("show-text"))
            .toggled(self.revealed)
            .focusable(false)
            .on_press(Message::Revealed(id))
            .key("peek")
        });
        overlay![row![typed, ..peek].spacing(6.0).margin(Insets {
            top: 0.0,
            right: FIELD_SIDES,
            bottom: 0.0,
            left: FIELD_SIDES,
        })]
        .min_size(0.0, FIELD_HEIGHT)
        .radius(meridian_toolkit::style::control_radius(FIELD_HEIGHT))
        .held_control(true, false)
        .focus_within()
        .margin(Insets {
            bottom: if self.error.is_some() { 10.0 } else { 20.0 },
            ..Insets::default()
        })
        .into()
    }
}

#[cfg(test)]
pub(crate) struct TestQuestions {
    driver: meridian_toolkit::testing::Driver<Cards>,
    next_id: Cell<u64>,
}

#[cfg(test)]
impl TestQuestions {
    pub(crate) fn new() -> Self {
        Self {
            driver: meridian_toolkit::testing::Driver::with_size(800.0, 600.0, Cards::new),
            next_id: Cell::new(0),
        }
    }

    pub(crate) fn ask(&mut self, question: Question, left: impl FnOnce() + 'static) -> Asked {
        self.ask_kind(
            CardKind::Prompt(Rc::new(question)),
            AnswerHandler::Once(Box::new(|_| {})),
            left,
        )
    }

    pub(crate) fn ask_choices(
        &mut self,
        question: ChoiceQuestion,
        chosen: impl FnOnce(usize) + 'static,
        left: impl FnOnce() + 'static,
    ) -> Asked {
        self.ask_kind(
            CardKind::Choices(Rc::new(question)),
            AnswerHandler::Choose(Box::new(chosen)),
            left,
        )
    }

    fn ask_kind(
        &mut self,
        kind: CardKind,
        handler: AnswerHandler,
        left: impl FnOnce() + 'static,
    ) -> Asked {
        let id = self.next_id.get() + 1;
        self.next_id.set(id);
        let sender = self.driver.sender();
        let asked = Asked(Rc::new(Taken {
            id,
            sender: sender.clone(),
            answered: RefCell::new(Some(handler)),
            left: RefCell::new(Some(Box::new(left))),
            away: Cell::new(false),
        }));
        sender.send(Message::Ask(asked.clone(), kind, None));
        self.driver.settle();
        asked
    }

    pub(crate) fn count(&self) -> usize {
        self.driver.with(|cards| cards.shown.len())
    }

    pub(crate) fn settle(&mut self) {
        self.driver.settle();
    }
}

#[cfg(test)]
mod tests {
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
    };

    use meridian_toolkit::{Secret, testing::Driver};

    use super::*;

    fn present_retryable(
        driver: &Driver<Cards>,
        submit: impl Fn(Secret, Asked) + 'static,
        left: impl FnOnce() + 'static,
    ) -> Asked {
        let sender = driver.sender();
        let asked = Asked(Rc::new(Taken {
            id: 1,
            sender: sender.clone(),
            answered: RefCell::new(Some(AnswerHandler::UntilDone(Rc::new(submit)))),
            left: RefCell::new(Some(Box::new(left))),
            away: Cell::new(false),
        }));
        let question = Rc::new(Question {
            heading: "Unlock Vault".to_owned(),
            body: "Enter passphrase".to_owned(),
            answer: "_Unlock".to_owned(),
            kind: Answer::Suggested,
            answer_by_default: true,
            typed: Typed::Password,
        });
        sender.send(Message::Ask(
            asked.clone(),
            CardKind::Prompt(question),
            None,
        ));
        asked
    }

    #[test]
    fn a_mnemonic_is_the_letter_after_the_first_lone_underscore() {
        assert_eq!(
            super::mnemonic("_Empty Trash"),
            ("Empty Trash".to_owned(), Some('e'))
        );
        assert_eq!(
            super::mnemonic("Save __as _It"),
            ("Save _as It".to_owned(), Some('i'))
        );
        assert_eq!(super::mnemonic("Plain"), ("Plain".to_owned(), None));
    }

    #[test]
    fn retryable_password_card_shows_inline_error_clears_input_and_finishes_on_success() {
        let mut driver = Driver::with_size(800.0, 600.0, Cards::new);
        let attempts: Rc<RefCell<Vec<String>>> = Rc::default();
        let left_called = Rc::new(Cell::new(false));
        let attempts_cb = Rc::clone(&attempts);
        let left_cb = Rc::clone(&left_called);

        let asked = present_retryable(
            &driver,
            move |secret, _| attempts_cb.borrow_mut().push(secret.as_str().to_owned()),
            move || left_cb.set(true),
        );
        driver.settle();

        // Empty submit is ignored while persistent typing card has empty text.
        driver.send(Message::Answer(asked.clone()));
        assert!(attempts.borrow().is_empty());

        driver.send(Message::Typed(1, Secret::from("wrong")));
        driver.send(Message::Answer(asked.clone()));
        assert_eq!(*attempts.borrow(), vec!["wrong"]);
        assert!(driver.with(|cards| cards.shown[0].busy));

        asked.reject("Incorrect passphrase");
        driver.settle();
        assert!(driver.shows("Incorrect passphrase"));
        assert!(driver.with(|cards| {
            let card = &cards.shown[0];
            !card.busy && card.text.is_empty() && card.refusals == 1
        }));

        driver.send(Message::Typed(1, Secret::from("correct")));
        assert!(driver.with(|cards| cards.shown[0].error.is_none()));
        driver.send(Message::Answer(asked.clone()));
        assert_eq!(*attempts.borrow(), vec!["wrong", "correct"]);

        asked.finish();
        driver.settle();
        assert!(driver.with(|cards| cards.shown.is_empty()));
        assert!(!left_called.get());
    }

    #[test]
    fn retryable_password_card_cancels_on_escape() {
        let mut driver = Driver::with_size(800.0, 600.0, Cards::new);
        let left_called = Rc::new(Cell::new(false));
        let left_cb = Rc::clone(&left_called);

        present_retryable(&driver, |_, _| {}, move || left_cb.set(true));
        driver.settle();
        assert!(driver.shows("Unlock Vault"));

        driver.shortcut("Escape");
        assert!(driver.with(|cards| cards.shown.is_empty()));
        assert!(left_called.get());
    }

    #[test]
    fn busy_retryable_card_blocks_escape_and_cancel_until_rejected_or_dismissed() {
        let mut driver = Driver::with_size(800.0, 600.0, Cards::new);
        let left_called = Rc::new(Cell::new(false));
        let left_cb = Rc::clone(&left_called);

        let asked = present_retryable(&driver, |_, _| {}, move || left_cb.set(true));
        driver.settle();

        driver.send(Message::Typed(1, Secret::from("pass")));
        driver.send(Message::Answer(asked.clone()));
        assert!(driver.with(|cards| cards.shown[0].busy));

        // Escape and direct Leave messages are ignored while busy.
        driver.shortcut("Escape");
        driver.send(Message::Leave(asked.clone()));
        assert_eq!(driver.with(|cards| cards.shown.len()), 1);
        assert!(!left_called.get());

        // Rejecting clears busy so Escape cancels normally again.
        asked.reject("Incorrect passphrase");
        driver.settle();
        assert!(driver.with(|cards| !cards.shown[0].busy));
        driver.shortcut("Escape");
        assert!(driver.with(|cards| cards.shown.is_empty()));
        assert!(left_called.get());

        // Programmatic dismiss (e.g. drive unplug) still closes a busy card.
        let left_unplug = Rc::new(Cell::new(false));
        let left_unplug_cb = Rc::clone(&left_unplug);
        let asked_unplug = present_retryable(&driver, |_, _| {}, move || left_unplug_cb.set(true));
        driver.settle();
        driver.send(Message::Typed(1, Secret::from("pass")));
        driver.send(Message::Answer(asked_unplug.clone()));
        assert!(driver.with(|cards| cards.shown[0].busy));

        asked_unplug.dismiss();
        driver.settle();
        assert!(driver.with(|cards| cards.shown.is_empty()));
        assert!(left_unplug.get());
    }

    #[test]
    fn choice_question_renders_all_actions_and_dispatches_selected_choice() {
        let mut questions = TestQuestions::new();
        let picked = Rc::new(Cell::new(None));
        let left = Rc::new(Cell::new(false));
        let picked_cb = Rc::clone(&picked);
        let left_cb = Rc::clone(&left);
        let asked = questions.ask_choices(
            ChoiceQuestion {
                heading: "Transfers are running".to_owned(),
                body: "Wait for transfers to finish.".to_owned(),
                cancel: "_Keep Copying".to_owned(),
                choices: vec![
                    Choice {
                        label: "_Eject When Finished".to_owned(),
                        kind: Answer::Suggested,
                        by_default: true,
                    },
                    Choice {
                        label: "Cancel _Transfers & Eject".to_owned(),
                        kind: Answer::Destructive,
                        by_default: false,
                    },
                ],
            },
            move |index| picked_cb.set(Some(index)),
            move || left_cb.set(true),
        );
        assert!(questions.driver.shows("Eject When Finished"));
        assert!(questions.driver.shows("Cancel Transfers & Eject"));
        assert!(questions.driver.shows("Keep Copying"));

        questions.driver.send(Message::Choose(asked, 1));
        assert_eq!(picked.get(), Some(1));
        assert!(!left.get());
        assert_eq!(questions.count(), 0);

        let left_esc = Rc::new(Cell::new(false));
        let left_esc_cb = Rc::clone(&left_esc);
        questions.ask_choices(
            ChoiceQuestion {
                heading: "Transfers are running".to_owned(),
                body: "Wait".to_owned(),
                cancel: "_Keep Copying".to_owned(),
                choices: vec![Choice {
                    label: "_Eject When Finished".to_owned(),
                    kind: Answer::Suggested,
                    by_default: true,
                }],
            },
            |_| panic!("escape must not invoke a choice"),
            move || left_esc_cb.set(true),
        );
        questions.driver.shortcut("Escape");
        assert!(left_esc.get());
        assert_eq!(questions.count(), 0);
    }
}
