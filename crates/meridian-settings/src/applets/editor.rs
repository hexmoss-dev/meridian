use std::rc::Rc;

use meridian_applets::{
    program,
    settings::{self as applet_settings, AppletValue, Kind as SettingKind, Setting},
};
use meridian_config::groups;
use meridian_locale::tr;
use meridian_toolkit::{
    Align, Answer, Paint, Secret, Sender, Steps, View, Widget, WidgetInput, WidgetLayout,
    WidgetLook, card_list, color_chooser, combo_row, dialog, empty, entry, entry_row, files, hex,
    icon, list_row, paint, parse_hex, sections, spin_row, style::DISABLED, switch_row,
};

use super::{
    Applets, Message,
    rows::{applet_icon, launcher_icon_row},
    sources::unread_because,
};
use crate::{
    config,
    date_time::{describe_zone, time_zones, zones_dialog},
    rows::row_button,
    window::{Asked, Message as Shown, Reply, Ui},
};

const DIALOG_WIDTH: f32 = 420.0;

pub(super) enum Open {
    Picker,
    Settings(String),
    Color {
        instance: String,
        key: String,
    },
    Zones {
        instance: String,
        key: String,
        search: String,
    },
}

impl Applets {
    pub(super) fn ask_secret(&self, instance: &str, key: &str, name: &str) {
        let (owner, instance, key) = (self.owner, instance.to_owned(), key.to_owned());
        self.sender.send(Shown::Ask(Rc::new(Asked {
            field: Some(String::new()),
            secret: true,
            ..Asked::new(
                name.to_owned(),
                tr!("it-is-kept-in-your-keyring"),
                vec![
                    Reply::close(tr!("cancel")),
                    Reply::with_text(tr!("save"), Answer::Suggested, move |secret| {
                        Shown::Applets(
                            owner,
                            Message::KeepSecret(
                                instance.clone(),
                                key.clone(),
                                Secret::from(secret),
                            ),
                        )
                    }),
                ],
            )
        })));
    }

    pub(super) fn keep_secret(&self, instance: &str, key: &str, secret: Option<Secret>) {
        let (sender, instance, key) = (self.sender.clone(), instance.to_owned(), key.to_owned());
        let label = tr!(
            "applet-setting-key-of-instance",
            key = &key,
            instance = &instance
        );
        meridian_loop::spawn(async move {
            let (kept, mark) = match &secret {
                Some(secret) => (
                    meridian_applets::secrets::store(&instance, &key, &label, secret.as_str())
                        .await,
                    applet_settings::secret_kept(),
                ),
                None => (
                    meridian_applets::secrets::delete(&instance, Some(&key)).await,
                    AppletValue::Text(String::new()),
                ),
            };
            match kept {
                Ok(()) => config::change::<groups::Panel>(move |panel| {
                    applet_settings::set(panel, &instance, &key, &mark);
                }),
                Err(error) => sender.send(Shown::Ask(Rc::new(Asked::failure(
                    if secret.is_some() {
                        tr!("the-keyring-could-not-keep-it")
                    } else {
                        tr!("could-not-clear-secret")
                    },
                    error.to_string(),
                )))),
            }
        });
    }

    pub(super) fn apply_setting(&mut self, instance: &str, key: &str, value: &AppletValue) {
        let (set, key, value) = (instance.to_owned(), key.to_owned(), value.clone());
        config::change::<groups::Panel>(move |panel| {
            applet_settings::set(panel, &set, &key, &value);
        });
        match &self.open {
            Some(Open::Color { instance, key }) => {
                self.sender.send(Shown::Undraft(color_draft(key)));
                self.open = Some(Open::Settings(instance.clone()));
            }
            Some(Open::Zones { instance, .. }) => {
                self.open = Some(Open::Settings(instance.clone()));
            }
            _ => {}
        }
    }

    pub(super) fn open_zones(&mut self, instance: &str, key: &str) {
        self.open = Some(Open::Zones {
            instance: instance.to_owned(),
            key: key.to_owned(),
            search: String::new(),
        });
        if self.zones.is_none() {
            let (sender, owner) = (self.sender.clone(), self.owner);
            meridian_loop::spawn(async move {
                let zones = time_zones().await;
                sender.send(Shown::Applets(owner, Message::Listed(zones)));
            });
        }
    }

    pub(super) fn close_dialog(&mut self) {
        self.open = match self.open.take() {
            Some(Open::Color { instance, key }) => {
                self.sender.send(Shown::Undraft(color_draft(&key)));
                Some(Open::Settings(instance))
            }
            Some(Open::Zones { instance, .. }) => Some(Open::Settings(instance)),
            _ => None,
        };
    }

    pub fn dialog(&self, ui: &Ui) -> Option<View<Shown>> {
        match self.open.as_ref()? {
            Open::Picker => Some(self.picker(ui)),
            Open::Settings(instance) => self.settings_dialog(ui, instance),
            Open::Color { instance, key } => {
                let current = applet_value(instance, key)
                    .and_then(|value| value.as_str().and_then(parse_hex));
                let id = color_draft(key);
                let text = ui
                    .draft(&id)
                    .map_or_else(|| current.map(hex).unwrap_or_default(), str::to_owned);
                let (instance, key, owner) = (instance.clone(), key.clone(), self.owner);
                let (edited_id, picked_id, closed_id) = (id.clone(), id.clone(), id);
                Some(color_chooser(
                    tr!("choose-a-color"),
                    current,
                    &text,
                    move |text| Shown::Draft(edited_id.clone(), text),
                    move |color| {
                        Shown::Both(Rc::from([
                            Shown::Undraft(picked_id.clone()),
                            Shown::Applets(
                                owner,
                                Message::Set(
                                    instance.clone(),
                                    key.clone(),
                                    AppletValue::Text(hex(color)),
                                ),
                            ),
                        ]))
                    },
                    Shown::Both(Rc::from([
                        Shown::Undraft(closed_id),
                        self.told(Message::Close),
                    ])),
                ))
            }
            Open::Zones {
                instance,
                key,
                search,
            } => {
                let (instance, key, owner) = (instance.clone(), key.clone(), self.owner);
                Some(zones_dialog(
                    tr!("time-zone"),
                    self.zones.as_deref(),
                    search,
                    move |text| Shown::Applets(owner, Message::Search(text)),
                    move |zone| {
                        Shown::Applets(
                            owner,
                            Message::Set(instance.clone(), key.clone(), AppletValue::Text(zone)),
                        )
                    },
                    self.told(Message::Close),
                ))
            }
        }
    }

    fn picker(&self, ui: &Ui) -> View<Shown> {
        let placed: Vec<String> = self
            .placed(&self.connector(ui))
            .into_iter()
            .map(|(_, instance)| meridian_applets::kind(&instance).to_owned())
            .collect();
        let all = self.offered(self.owner.place());
        let rows = all.iter().map(|offered| {
            let taken = offered.once && placed.contains(&offered.id);
            let elsewhere = offered.source().is_some_and(|source| {
                all.iter()
                    .any(|other| other.id == offered.id && other.source() != Some(source))
            });
            let subtitle = match offered.source() {
                _ if taken => tr!("placed-already"),
                Some(program::LOCAL_SOURCE) if elsewhere => tr!("from-your-applets-folder"),
                Some(source) if elsewhere => tr!("from-source", source = source),
                _ => offered.description.clone(),
            };
            let picked = Message::Picked(offered.id.clone(), offered.source().map(str::to_owned));
            let row = list_row(offered.name.clone())
                .subtitle(subtitle)
                .prefix(applet_icon(&offered.icon))
                .on_press_maybe((!taken).then(|| self.told(picked)));
            let row = if taken { row.opacity(DISABLED) } else { row };
            View::from(row.key((&offered.id, offered.source())))
        });
        // Listed for their authors to see why, and not to be picked.
        let unreadable = self.unreadable.iter().map(|unreadable| {
            let folder = &unreadable.folder;
            let name = folder.file_name().map_or_else(
                || folder.display().to_string(),
                |name| name.to_string_lossy().into_owned(),
            );
            let warning = icon("dialog-warning-symbolic", 16.0).foreground(paint::WARNING_TEXT);
            list_row(name)
                .subtitle(unread_because(&unreadable.error))
                .prefix(warning)
                .key(("unreadable", folder.display().to_string()))
                .into()
        });
        let rows: Vec<View<Shown>> = rows.chain(unreadable).collect();
        let content = sections([card_list(rows)])
            .scrolled()
            .max_content_size(ui.dialog_room());
        dialog(tr!("add-applet"), self.told(Message::Close), content)
            .width(DIALOG_WIDTH)
            .into()
    }

    fn settings_dialog(&self, ui: &Ui, instance: &str) -> Option<View<Shown>> {
        let offered = self.offered_as(meridian_applets::kind(instance))?;
        let mut rows = Vec::new();
        match offered.id.as_str() {
            "window" => {
                rows.push(config::switch::<groups::Panel>(
                    |panel| &mut panel.window_icon,
                    "window-icon",
                    tr!("show-the-icon"),
                    "",
                ));
                rows.push(config::choices::<groups::Panel, _>(
                    |panel| &mut panel.window_label,
                    "window-label",
                    tr!("name-it-by"),
                    "",
                    vec![
                        (groups::WindowLabel::Title, tr!("its-title")),
                        (groups::WindowLabel::AppName, tr!("its-app")),
                        (groups::WindowLabel::None, tr!("nothing")),
                    ],
                ));
            }
            "show-apps" => rows.push(launcher_icon_row()),
            "apps" => {
                rows.push(config::switch::<groups::Dock>(
                    |dock| &mut dock.show_running_apps,
                    "show-running-apps",
                    tr!("show-running-apps"),
                    tr!("apps-with-windows-open-join-the"),
                ));
                rows.push(config::switch::<groups::Dock>(
                    |dock| &mut dock.show_force_quit,
                    "show-force-quit",
                    tr!("show-force-quit"),
                    tr!("show-force-quit-subtitle"),
                ));
            }
            "minimized" => rows.push(config::switch::<groups::Dock>(
                |dock| &mut dock.hide_minimized_apps,
                "hide-minimized-apps",
                tr!("hide-their-apps"),
                tr!("apps-that-cannot-open-another-window"),
            )),
            _ => {}
        }
        let values = applet_settings::values(&config::get(), instance, &offered.settings);
        for (setting, (_, value)) in offered.settings.iter().zip(values) {
            rows.push(self.setting_row(ui, instance, setting, &value));
        }
        let content = sections([card_list(rows)])
            .scrolled()
            .max_content_size(ui.dialog_room());
        Some(
            dialog(offered.name, self.told(Message::Close), content)
                .width(DIALOG_WIDTH)
                .into(),
        )
    }

    fn setting_row(
        &self,
        ui: &Ui,
        instance: &str,
        setting: &Setting,
        value: &AppletValue,
    ) -> View<Shown> {
        let owner = self.owner;
        let (instance, key) = (instance.to_owned(), setting.key.clone());
        let set: Rc<dyn Fn(AppletValue) -> Shown> = {
            let (instance, key) = (instance.clone(), key.clone());
            Rc::new(move |value: AppletValue| {
                Shown::Applets(owner, Message::Set(instance.clone(), key.clone(), value))
            })
        };
        let text = value.as_str().unwrap_or_default().to_owned();
        let row = match &setting.kind {
            SettingKind::Text => text_setting_row(ui, &instance, &key, setting, &text, &set),
            SettingKind::Switch => {
                let on = value.as_bool().unwrap_or(false);
                switch_row(setting.name.clone(), on, set(AppletValue::Switch(!on))).into()
            }
            SettingKind::Number(least, most) => {
                let number = value.as_number().unwrap_or(*least);
                View::from(spin_row(
                    setting.name.clone(),
                    f64::from(number),
                    Steps::new(f64::from(*least), f64::from(*most), 1.0),
                    move |number| set(AppletValue::Number(number.round() as i32)),
                ))
            }
            SettingKind::Choice(choices) => {
                choice_setting_row(setting, choices, &text, Rc::clone(&set))
            }
            SettingKind::Color => self.color_setting_row(&instance, &key, setting, &text),
            SettingKind::File { folder, filters } => {
                self.file_setting_row(setting, *folder, filters, text, set)
            }
            SettingKind::Secret => self.secret_setting_row(&instance, &key, setting, &text),
            SettingKind::TimeZone => {
                self.time_zone_setting_row(&instance, &key, setting, &text, &set)
            }
        };
        row.key(key)
    }

    fn color_setting_row(
        &self,
        instance: &str,
        key: &str,
        setting: &Setting,
        text: &str,
    ) -> View<Shown> {
        let color = parse_hex(text);
        let swatch = empty()
            .min_size(24.0, 24.0)
            .radius(meridian_toolkit::style::control_radius(24.0))
            .background(color.map_or([0.0; 4], meridian_toolkit::color_of))
            .border(1.0, Paint::Foreground(0.15))
            .align(Align::Center, Align::Center);
        list_row(setting.name.clone())
            .suffix(swatch)
            .on_press(self.told(Message::Color(instance.to_owned(), key.to_owned())))
            .into()
    }

    fn file_setting_row(
        &self,
        setting: &Setting,
        folder: bool,
        filters: &[String],
        text: String,
        set: Rc<dyn Fn(AppletValue) -> Shown>,
    ) -> View<Shown> {
        let (sender, title) = (self.sender.clone(), setting.name.clone());
        let filters = filters.to_vec();
        let clear = (!text.is_empty()).then(|| {
            row_button(
                "edit-clear-symbolic",
                &tr!("clear"),
                set(AppletValue::Text(String::new())),
            )
        });
        let pressed = Shown::Choose(Rc::new(move || {
            let (sender, title, set) = (sender.clone(), title.clone(), Rc::clone(&set));
            let filters = filters.clone();
            meridian_loop::spawn(async move {
                let mut asked = files::Asked::new(title.as_str()).folder(folder);
                if !filters.is_empty() {
                    asked = asked.filter(title.as_str(), filters);
                }
                let chosen = files::open(asked).await;
                match chosen {
                    Ok(paths) => {
                        if let Some(path) = paths.first() {
                            sender.send(set(AppletValue::Text(path.display().to_string())));
                        }
                    }
                    Err(error) => tracing::warn!("no file chosen: {error}"),
                }
            });
        }));
        list_row(setting.name.clone())
            .subtitle(text)
            .suffixes(clear)
            .on_press(pressed)
            .into()
    }

    fn secret_setting_row(
        &self,
        instance: &str,
        key: &str,
        setting: &Setting,
        text: &str,
    ) -> View<Shown> {
        let described = if text.is_empty() {
            tr!("not-set")
        } else {
            tr!("kept-in-the-keyring")
        };
        let clear = (!text.is_empty()).then(|| {
            row_button(
                "edit-clear-symbolic",
                &tr!("clear"),
                self.told(Message::ClearSecret(instance.to_owned(), key.to_owned())),
            )
        });
        let asked = Message::AskSecret(instance.to_owned(), key.to_owned(), setting.name.clone());
        list_row(setting.name.clone())
            .subtitle(described)
            .suffixes(clear)
            .on_press(self.told(asked))
            .into()
    }

    fn time_zone_setting_row(
        &self,
        instance: &str,
        key: &str,
        setting: &Setting,
        text: &str,
        set: &Rc<dyn Fn(AppletValue) -> Shown>,
    ) -> View<Shown> {
        let described = if text.is_empty() {
            tr!("the-local-time")
        } else {
            describe_zone(text)
        };
        let local = (!text.is_empty()).then(|| {
            row_button(
                "edit-undo-symbolic",
                &tr!("the-local-time"),
                set(AppletValue::Text(String::new())),
            )
        });
        list_row(setting.name.clone())
            .subtitle(described)
            .suffixes(local)
            .on_press(self.told(Message::Zones(instance.to_owned(), key.to_owned())))
            .into()
    }
}

fn text_setting_row(
    ui: &Ui,
    instance: &str,
    key: &str,
    setting: &Setting,
    text: &str,
    set: &Rc<dyn Fn(AppletValue) -> Shown>,
) -> View<Shown> {
    let id = format!("applet:{instance}:{key}");
    let shown = ui.draft(&id).map_or_else(|| text.to_owned(), str::to_owned);
    let applied = Shown::Both(Rc::from([
        set(AppletValue::Text(shown.clone())),
        Shown::Undraft(id.clone()),
    ]));
    let edited = id.clone();
    let field = entry(&shown)
        .on_input(move |text| Shown::Draft(edited.clone(), text))
        .on_submit(applied.clone())
        .align(Align::Fill, Align::Center);
    let apply =
        (shown != text).then(|| row_button("object-select-symbolic", &tr!("apply"), applied));
    entry_row(setting.name.clone(), field)
        .suffixes(apply)
        .into()
}

fn choice_setting_row(
    setting: &Setting,
    choices: &[(String, String)],
    text: &str,
    set: Rc<dyn Fn(AppletValue) -> Shown>,
) -> View<Shown> {
    let names: Vec<String> = choices.iter().map(|(_, name)| name.clone()).collect();
    let chosen = choices
        .iter()
        .position(|(choice, _)| choice == text)
        .unwrap_or(0);
    let values: Vec<String> = choices.iter().map(|(choice, _)| choice.clone()).collect();
    combo_row(setting.name.clone(), &names, chosen, move |at| {
        set(AppletValue::Text(values[at].clone()))
    })
    .into()
}

pub(super) fn copy_settings(sender: &Sender<Shown>, from: &str, to: &str) {
    let kept = applet_settings::kept(&config::get(), from);
    let secrets = kept.values().any(|value| {
        value
            .as_str()
            .is_some_and(|marked| marked.starts_with(applet_settings::SECRET_KEPT))
    });
    let given = to.to_owned();
    config::change::<groups::Panel>(move |panel| {
        for (key, value) in &kept {
            applet_settings::set(panel, &given, key, value);
        }
    });
    if !secrets {
        return;
    }
    let (sender, from, to) = (sender.clone(), from.to_owned(), to.to_owned());
    meridian_loop::spawn(async move {
        let copied = async {
            for (key, secret) in meridian_applets::secrets::read(&from).await? {
                let label = tr!("applet-setting-key-of-instance", key = &key, instance = &to);
                meridian_applets::secrets::store(&to, &key, &label, &secret).await?;
            }
            Ok::<(), meridian_services::secret::SecretError>(())
        };
        report_secret_copy_result(&sender, &from, &to, copied.await);
    });
}

pub(super) fn report_secret_copy_result(
    sender: &Sender<Shown>,
    from: &str,
    to: &str,
    result: Result<(), meridian_services::secret::SecretError>,
) {
    if let Err(error) = result {
        tracing::warn!("the secrets of {from} were not copied to {to}: {error}");
        sender.send(Shown::Toast(tr!("the-keyring-did-not-do-it")));
    }
}

fn applet_value(instance: &str, key: &str) -> Option<AppletValue> {
    applet_settings::kept(&config::get(), instance).remove(key)
}

fn color_draft(key: &str) -> String {
    format!("color:{key}")
}
