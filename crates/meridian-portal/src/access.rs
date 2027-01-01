//! org.freedesktop.impl.portal.Access: the "may this app use the
//! microphone" question, asked on behalf of whichever portal needs an
//! answer.

use std::rc::Rc;

use zbus::OwnedObjectPath;

use crate::{
    compositor::Compositor,
    options,
    portal::{
        self, Bus, Call, ConcurrencyLimit, OBJECT_PATH, Properties, Refusal, Registration,
        Response, Return,
    },
    question::{Answer, Choice, Extra, Question, Text},
    request::Request,
};

// Bounds concurrent access dialogs to prevent unbounded window and task accumulation.
const MAX_ACCESS_REQUESTS: usize = 32;

const NAME: &str = "org.freedesktop.impl.portal.Access";
/// Bounds choice groups in one access dialog so a caller cannot exhaust memory.
const MAX_CHOICES: usize = 16;
/// Bounds options per choice group in one access dialog.
const MAX_CHOICE_OPTIONS: usize = 64;
/// Bounds individual text fields in an access dialog.
const MAX_TEXT_BYTES: usize = 2048;
const INTERFACE: &str = r#"<node>
  <interface name="org.freedesktop.impl.portal.Access">
    <method name="AccessDialog">
      <arg type="o" name="handle" direction="in"/>
      <arg type="s" name="app_id" direction="in"/>
      <arg type="s" name="parent_window" direction="in"/>
      <arg type="s" name="title" direction="in"/>
      <arg type="s" name="subtitle" direction="in"/>
      <arg type="s" name="body" direction="in"/>
      <arg type="a{sv}" name="options" direction="in"/>
      <arg type="u" name="response" direction="out"/>
      <arg type="a{sv}" name="results" direction="out"/>
    </method>
  </interface>
</node>"#;

pub struct Access {
    _registration: Registration,
}

struct Dialog {
    handle: OwnedObjectPath,
    parent_window: String,
    text: Text,
    choices: Vec<Choice>,
}

impl Dialog {
    fn parse(call: &Call) -> Result<Self, Refusal> {
        let (handle, _app_id, parent_window, title, subtitle, body, options): (
            OwnedObjectPath,
            String,
            String,
            String,
            String,
            String,
            Properties,
        ) = call.args()?;
        let deny_label = options::text(&options, "deny_label");
        let grant_label = options::text(&options, "grant_label");
        let icon = options::text(&options, "icon");
        validate_text("parent_window", &parent_window)?;
        validate_text("title", &title)?;
        validate_text("subtitle", &subtitle)?;
        validate_text("body", &body)?;
        validate_text("deny_label", &deny_label)?;
        validate_text("grant_label", &grant_label)?;
        validate_text("icon", &icon)?;
        Ok(Self {
            handle,
            parent_window,
            text: Text {
                title,
                subtitle,
                body,
                deny_label,
                grant_label,
                icon,
                modal: options::flag(&options, "modal", true),
            },
            choices: parse_choices(&options)?,
        })
    }
}

impl Access {
    pub fn export(bus: &Bus, compositor: &Rc<Compositor>) -> Result<Self, Refusal> {
        let limit = ConcurrencyLimit::new(MAX_ACCESS_REQUESTS);
        let compositor = Rc::clone(compositor);
        let registration = bus.register(
            OBJECT_PATH,
            (NAME, INTERFACE),
            portal::no_properties,
            move |call| {
                let guard = match limit.acquire("access") {
                    Ok(guard) => guard,
                    Err(refused) => return call.reply(Err(refused)),
                };
                let dialog = match Dialog::parse(&call) {
                    Ok(dialog) => dialog,
                    Err(refused) => return call.reply(Err(refused)),
                };
                let compositor = Rc::clone(&compositor);
                meridian_loop::spawn(async move {
                    let _guard = guard;
                    if !compositor.ensure_question().await {
                        return call.reply(Err(portal::failed("there is no display to ask on")));
                    }
                    let request = match Request::export(call.bus(), &dialog.handle) {
                        Ok(request) => request,
                        Err(refused) => return call.reply(Err(refused)),
                    };
                    let answer = ask(request, dialog).await;
                    call.reply(answer);
                });
            },
        )?;
        Ok(Self {
            _registration: registration,
        })
    }
}

async fn ask(mut request: Request, dialog: Dialog) -> Result<Return, Refusal> {
    let mut question = Question::new(
        &dialog.text,
        dialog.choices,
        Extra::Nothing,
        &dialog.parent_window,
    );
    let mut results = portal::Results::new();
    let response = match request.unless_closed(question.answer()).await {
        Some(Answer {
            granted, choices, ..
        }) => {
            if !choices.is_empty() {
                results.insert("choices".to_owned(), portal::owned(choices));
            }
            if granted {
                Response::Success
            } else {
                Response::Cancelled
            }
        }
        None => Response::Other,
    };
    Ok(portal::response(response, results))
}

fn validate_text(field: &str, value: &str) -> Result<(), Refusal> {
    if value.len() > MAX_TEXT_BYTES {
        return Err(portal::invalid(format!(
            "access dialog {field} exceeds {MAX_TEXT_BYTES} bytes"
        )));
    }
    Ok(())
}

fn parse_choices(options: &Properties) -> Result<Vec<Choice>, Refusal> {
    let raw =
        options::option::<Vec<(String, String, Vec<(String, String)>, String)>>(options, "choices")
            .unwrap_or_default();
    if raw.len() > MAX_CHOICES {
        return Err(portal::invalid(format!(
            "access dialog choices exceed {MAX_CHOICES}"
        )));
    }
    let mut parsed = Vec::with_capacity(raw.len());
    for (id, label, items, initial) in raw {
        validate_text("choice id", &id)?;
        validate_text("choice label", &label)?;
        validate_text("choice initial", &initial)?;
        if items.len() > MAX_CHOICE_OPTIONS {
            return Err(portal::invalid(format!(
                "access dialog choice options exceed {MAX_CHOICE_OPTIONS}"
            )));
        }
        for (option_id, option_label) in &items {
            validate_text("option id", option_id)?;
            validate_text("option label", option_label)?;
        }
        parsed.push(Choice {
            id,
            label,
            options: items,
            initial,
        });
    }
    Ok(parsed)
}

#[cfg(test)]
mod tests;
