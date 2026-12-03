use crate::{
    accounts::{Action, summary},
    ui,
    view::View,
};
use egui::{TextEdit, Ui};
use serde_json::{Value, json};
use string_platform::files::Pick;

const IMAGES: &str = "Profile pictures|*.jpg;*.jpeg;*.png;*.webp";

pub fn show(ui: &mut Ui, v: &mut View<'_>) {
    let a = &mut v.views.account;
    crate::screens::heading(ui, "Profile", "");
    let ctx = ui.ctx().clone();
    if a.me.is_null() && !a.recovery {
        let mut name =
            v.s.field("localProfileName")
                .as_str()
                .unwrap_or_default()
                .to_owned();
        if ui
            .add(
                TextEdit::singleline(&mut name)
                    .hint_text("Local profile name")
                    .char_limit(48),
            )
            .changed()
        {
            v.s.set_field("localProfileName", name.into());
        }
        if !a.local_loaded {
            use base64::Engine as _;
            a.local_loaded = true;
            a.local_image = v
                .s
                .field("localProfilePicture")
                .as_str()
                .filter(|s| s.len() <= 88000)
                .and_then(|s| base64::engine::general_purpose::STANDARD.decode(s).ok())
                .and_then(|p| crate::accounts::decode_picture(&p))
                .map(|image| {
                    ctx.load_texture("Local profile picture", image, egui::TextureOptions::LINEAR)
                });
        }
        if let Some(image) = &a.local_image {
            ui.image((image.id(), egui::vec2(88., 88.)));
            if ui::btn(ui, "Remove local picture").clicked() {
                a.local_image = None;
                v.s.set_field("localProfilePicture", Value::Null);
            }
        }
        if ui
            .add_enabled(!a.busy, egui::Button::new("Choose local picture"))
            .clicked()
        {
            let pick = Pick {
                title: "Choose a local profile picture",
                start: None,
                multi: false,
            };
            if let Ok(paths) = v.platform.files().choose(&pick, Some(IMAGES))
                && let Some(path) = paths.into_iter().next()
            {
                a.choose_local(path, &ctx);
            }
        }
        ui.add_space(12.);
        if a.enabled && a.worker.is_none() && ui::btn(ui, "Online accounts").clicked() {
            a.connect(&ctx);
        }
    }
    if !a.note.is_empty() {
        ui.label(&a.note);
    }
    if a.busy {
        ui.spinner();
    }
    let busy = a.busy;
    ui.add_enabled_ui(!busy, |ui| {
        let a = &mut v.views.account;
        if a.authenticator {
            ui.add(
                TextEdit::singleline(&mut a.code)
                    .password(true)
                    .hint_text("Six-digit authenticator code")
                    .char_limit(6),
            );
            if ui
                .add_enabled(a.code.len() == 6, egui::Button::new("Verify authenticator"))
                .clicked()
            {
                let code = std::mem::take(&mut a.code);
                a.send(Action::VerifyAuthenticator(code));
            }
            if ui::btn(ui, "Cancel sign-in").clicked() {
                a.send(Action::SignOut);
            }
        } else if a.recovery {
            if password(ui, &mut a.password, "New password", "Save password") {
                let entered = std::mem::take(&mut a.password);
                a.send(Action::Password(entered));
            }
        } else if a.worker.is_some() && a.me.is_null() {
            form(ui, a);
        } else if !a.me.is_null() {
            editor(ui, v);
        }
    });
}

fn password(ui: &mut Ui, value: &mut String, hint: &str, button: &str) -> bool {
    ui.add(
        TextEdit::singleline(value)
            .password(true)
            .hint_text(hint)
            .char_limit(256),
    );
    ui.add_enabled(!value.is_empty(), egui::Button::new(button))
        .clicked()
}

fn form(ui: &mut Ui, a: &mut crate::accounts::Account) {
    ui.horizontal(|ui| {
        for (i, name) in [
            "Sign in",
            "Create account",
            "Reset password",
            "Verify email",
        ]
        .into_iter()
        .enumerate()
        {
            if ui.selectable_label(a.form == i as u8, name).clicked() {
                a.password.clear();
                a.code.clear();
                a.form = i as u8;
            }
        }
    });
    ui.add(
        TextEdit::singleline(&mut a.email)
            .hint_text("Email")
            .char_limit(254),
    );
    let email = a.email.trim().to_owned();
    match a.form {
        0 if password(ui, &mut a.password, "Password", "Sign in") => {
            let entered = std::mem::take(&mut a.password);
            a.send(Action::SignIn(email, entered));
        }
        1 if password(
            ui,
            &mut a.password,
            "At least 12 characters",
            "Create account",
        ) =>
        {
            if a.password.chars().count() < 12 {
                a.note = "Use at least 12 characters.".into();
            } else {
                let entered = std::mem::take(&mut a.password);
                a.send(Action::SignUp(email, entered));
                a.form = 3;
            }
        }
        2 | 3 => {
            if a.form == 2 && ui::btn(ui, "Send recovery code").clicked() {
                a.send(Action::RequestReset(email.clone()));
            }
            ui.add(
                TextEdit::singleline(&mut a.code)
                    .hint_text("Email code")
                    .char_limit(8),
            );
            if ui
                .add_enabled(!a.code.is_empty(), egui::Button::new("Verify code"))
                .clicked()
            {
                let code = std::mem::take(&mut a.code);
                a.send(Action::Verify(email, code, a.form == 2));
            }
        }
        _ => {}
    }
}

fn editor(ui: &mut Ui, v: &mut View<'_>) {
    let a = &mut v.views.account;
    ui.horizontal(|ui| {
        if ui::btn(ui, "Refresh profile").clicked() {
            a.rpc("self", json!({}));
        }
        if ui::btn(ui, "Sign out").clicked() {
            a.send(Action::SignOut);
        }
    });
    ui.horizontal(|ui| {
        ui.add(
            TextEdit::singleline(&mut a.handle)
                .hint_text("Username")
                .char_limit(24),
        );
        if ui::btn(ui, "Save username").clicked() {
            a.rpc("handle", json!({"handle":a.handle.trim()}));
        }
    });
    ui.horizontal(|ui| {
        if ui::btn(ui, "Choose picture").clicked() {
            let pick = Pick {
                title: "Choose a profile picture",
                start: None,
                multi: false,
            };
            match v.platform.files().choose(&pick, Some(IMAGES)) {
                Ok(paths) => {
                    if let Some(path) = paths.into_iter().next() {
                        a.send(Action::Upload(path));
                    }
                }
                Err(_) => a.note = "Could not open the picture picker.".into(),
            }
        }
        if let Some(rev) = a.me["pending_avatar"]
            .as_str()
            .or_else(|| a.me["avatar"].as_str())
            && let Some(id) = a.me["id"].as_str()
        {
            if ui::btn(ui, "View my picture").clicked() {
                a.picture(id.to_owned(), rev.to_owned());
            }
            if ui::btn(ui, "Remove picture").clicked() {
                a.image = None;
                a.send(Action::RemoveAvatar);
            }
        }
    });
    if !a.me["pending_avatar"].is_null() {
        ui.label("New picture is pending public review.");
    }
    if a.me["id"].as_str() == Some(a.image_for.as_str())
        && let Some(image) = &a.image
    {
        ui.image((image.id(), egui::vec2(88., 88.)));
    }
    let public = a.me["public"] == true;
    ui.label(if public {
        "Public to signed-in String users"
    } else {
        "Private"
    });
    if public {
        if ui::btn(ui, "Make private").clicked() {
            a.set_consent(v.s, Vec::new(), true);
        }
    } else {
        if ui::btn(ui, "Make public").clicked() {
            a.private_confirm = true;
        }
        if a.private_confirm {
            ui.label(format!(
                "@{} will be visible to signed-in users who know your username.",
                a.me["handle"].as_str().unwrap_or_default()
            ));
            if ui::btn(ui, "Confirm public profile").clicked() {
                a.rpc("visibility", json!({"public":true}));
                a.private_confirm = false;
            }
            if ui::btn(ui, "Cancel").clicked() {
                a.private_confirm = false;
            }
        }
    }
    ui.separator();
    ui.heading("Shared listening statistics");
    if !v.s.field("profileRemoval").is_null() {
        ui.label("Removal pending");
    }
    for (key, label) in summary::FIELDS {
        let mut on = a.selection.iter().any(|field| field == key);
        if ui.checkbox(&mut on, label).changed() {
            a.preview = None;
            if on {
                a.selection.push(key.into());
            } else {
                a.selection.retain(|field| field != key);
            }
        }
    }
    ui.horizontal(|ui| {
        if ui::btn(ui, "Preview statistics").clicked() {
            let source = summary::Source::capture(v.s, &a.selection);
            a.preview = Some(summary::build(&source, &a.selection));
        }
        if ui
            .add_enabled(
                public && a.preview.is_some(),
                egui::Button::new("Save sharing choices"),
            )
            .clicked()
        {
            a.set_consent(v.s, a.selection.clone(), false);
        }
        if public && ui::btn(ui, "Remove shared statistics").clicked() {
            a.selection.clear();
            a.preview = None;
            a.set_consent(v.s, Vec::new(), false);
        }
    });
    if let Some(preview) = &a.preview {
        ui.label("Preview of selected statistics");
        statistics(ui, preview);
    }
    if a.me["fields"].as_array().is_some_and(|f| !f.is_empty()) {
        if ui::btn(ui, "Publish from this PC").clicked() {
            a.takeover = true;
        }
        if a.takeover {
            ui.label("This PC will publish future updates. It will replace any previous publishing device.");
            if ui::btn(ui, "Confirm publishing device").clicked() {
                a.select_device(true);
                a.takeover = false;
            }
            if ui::btn(ui, "Cancel").clicked() {
                a.takeover = false;
            }
        }
    }
    ui.separator();
    ui.heading("Find a public profile");
    ui.horizontal(|ui| {
        ui.add(
            TextEdit::singleline(&mut a.lookup)
                .hint_text("Username")
                .char_limit(24),
        );
        if ui::btn(ui, "Find").clicked() {
            a.other = Value::Null;
            a.image = None;
            a.rpc("find", json!({"handle":a.lookup.trim()}));
        }
    });
    if let Some(handle) = a.other["handle"].as_str().map(str::to_owned) {
        ui.strong(format!("@{handle}"));
        statistics(ui, &a.other["summary"]);
        if let Some(id) = a.other["id"].as_str()
            && let Some(rev) = a.other["avatar"].as_str()
        {
            if ui::btn(ui, "View picture").clicked() {
                a.picture(id.to_owned(), rev.to_owned());
            }
            if Some(a.image_for.as_str()) == a.other["id"].as_str()
                && let Some(image) = &a.image
            {
                ui.image((image.id(), egui::vec2(88., 88.)));
            }
        }
        ui.menu_button("Report profile", |ui| {
            for (kind,title) in [("avatar","Picture"),("handle","Username"),("profile","Profile")] {
                if kind=="avatar" && a.other["avatar"].is_null() {continue;}
                ui.menu_button(title,|ui| {
                    for (reason,label) in [("hate","Hateful content"),("sexual","Sexual content"),("violence","Violent content"),("impersonation","Impersonation"),("other","Other")] {
                        if ui.button(label).clicked() {
                            a.rpc("report",json!({"handle":handle,"kind":kind,"reason":reason,"avatar":a.other["avatar"]}));
                            ui.close();
                        }
                    }
                });
            }
        });
    }
    ui.separator();
    if ui::btn(ui, "Delete account").clicked() {
        a.delete_confirm = true;
    }
    if a.delete_confirm {
        ui.label("Delete your online profile, pictures and shared statistics. Your local library stays on this PC.");
        if password(
            ui,
            &mut a.password,
            "Current password",
            "Permanently delete account",
        ) {
            let entered = std::mem::take(&mut a.password);
            a.send(Action::Delete(entered));
            a.delete_confirm = false;
        }
        if ui::btn(ui, "Cancel").clicked() {
            a.delete_confirm = false;
            a.password.clear();
        }
    }
}

fn statistics(ui: &mut Ui, value: &Value) {
    for (key, label) in summary::FIELDS {
        let field = &value[key];
        if field.is_null() {
            continue;
        }
        let text = match key {
            "total" => format!("{} min", field),
            "periods" => format!(
                "Week {} min · Month {} min · Year {} min",
                field[0], field[1], field[2]
            ),
            "library" => format!(
                "{} songs · {} albums · {} artists",
                field[0], field[1], field[2]
            ),
            _ => field
                .as_array()
                .into_iter()
                .flatten()
                .map(|rank| {
                    rank.as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(" — ")
                })
                .collect::<Vec<_>>()
                .join("\n"),
        };
        ui.strong(label);
        ui.label(text);
    }
}
