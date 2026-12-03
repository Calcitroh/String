mod demo;
mod face;

use crate::{
    accounts::{Account, Action, summary},
    route::{Route, valid_handle},
    theme::{hud, pal},
    ui,
    view::View,
};
use egui::{Align, Context, Key, Layout, RichText, TextEdit, Ui, vec2};
use serde_json::{Value, json};
use std::path::Path;
use string_platform::files::Pick;

const IMAGES: &str = "Profile pictures|*.jpg;*.jpeg;*.png;*.webp";

#[derive(Default)]
pub struct ProfileView {
    demo: Option<demo::Demo>,
    edit: bool,
    sharing: bool,
}

impl ProfileView {
    pub fn new(root: &Path, ctx: &Context) -> Self {
        Self {
            demo: demo::Demo::load(root, ctx),
            ..Default::default()
        }
    }
}

pub fn show(ui: &mut Ui, v: &mut View<'_>) {
    let width = ui.available_width().min(1104.);
    ui.with_layout(Layout::top_down(Align::Center), |ui| {
        ui.allocate_ui_with_layout(vec2(width, 0.), Layout::top_down(Align::Min), |ui| {
            ui.set_width(width);
            page(ui, v);
        });
    });
}

fn page(ui: &mut Ui, v: &mut View<'_>) {
    let route = v.views.history.current.clone();
    let own = matches!(route, Route::Profile | Route::ProfilePreview);
    ui.horizontal(|ui| {
        let (space, _) = ui.allocate_exact_size(vec2(24., 24.), egui::Sense::hover());
        ui::logo_disc::paint(ui.ctx(), ui.painter(), space.center(), 11., 0., pal().hair2);
        ui.label(hud("STRING", 10.).color(pal().secondary));
        ui.add_space(14.);
        if tab(ui, "My Profile", own) {
            v.go(Route::Profile);
        }
        if tab(ui, "People", !own) {
            v.go(Route::People);
        }
    });
    ui.separator();
    ui.add_space(10.);
    let note = &v.views.account.note;
    if !note.is_empty() {
        ui.label(RichText::new(note).color(pal().secondary));
    }
    if v.views.account.busy {
        ui.spinner();
    }
    if v.views.account.deletion_only() {
        let a = &mut v.views.account;
        let deleting = a.me["state"] == "deleting";
        if deleting {
            ui.heading("Finish account deletion");
            ui.label("Your profile is hidden. Enter your current password to finish removing your account.");
        } else {
            ui.heading("Profile access restricted");
            ui.label(
                "Your profile is hidden. You can sign out or permanently delete your account.",
            );
        }
        ui.add_enabled_ui(!a.busy, |ui| {
            let button = if deleting {
                "Finish deletion"
            } else {
                "Permanently delete account"
            };
            if password(ui, &mut a.password, "Current password", button) {
                let password = std::mem::take(&mut a.password);
                a.send(Action::Delete(password));
            }
            if ui::btn(ui, "Sign out").clicked() {
                a.send(Action::SignOut);
            }
        });
        return;
    }
    match route {
        Route::People => people(ui, v),
        Route::PublicProfile(handle) => public_profile(ui, v, &handle),
        Route::ProfileDemo => {
            back(ui, v, "← People", Route::People);
            if let Some(demo) = &v.views.profile.demo {
                face::demo(ui, demo);
            } else {
                ui.label("The demo profile is unavailable.");
            }
        }
        Route::ProfilePreview => {
            back(ui, v, "← My Profile", Route::Profile);
            let a = &mut v.views.account;
            if a.me.is_null() {
                ui.label("Sign in to preview your online profile.");
                return;
            }
            if a.me["public"] != true || a.me["state"] != "active" {
                ui.label("Your profile is private. Other listeners cannot view it.");
                return;
            }
            request_photo(a, false, false);
            let summary = &a.me["summary"];
            face::hero(
                ui,
                a.me["handle"].as_str().unwrap_or("My Profile"),
                "VISITOR PREVIEW",
                photo(a, false, false),
                summary["total"].as_u64(),
            );
            face::statistics(ui, summary);
        }
        _ => owner(ui, v),
    }
}

fn tab(ui: &mut Ui, label: &str, active: bool) -> bool {
    let ink = if active { pal().text } else { pal().muted };
    let response = ui.add(egui::Button::new(RichText::new(label).color(ink)).frame(false));
    if active {
        ui.painter().hline(
            response.rect.x_range(),
            response.rect.bottom() + 3.,
            (1.5, pal().text),
        );
    }
    response.clicked()
}

fn back(ui: &mut Ui, v: &mut View<'_>, label: &str, route: Route) {
    if ui::btn(ui, label).clicked() {
        v.go(route);
    }
    ui.add_space(7.);
}

fn picture_key(a: &Account, other: bool, pending: bool) -> Option<(&str, &str)> {
    let value = if other { &a.other } else { &a.me };
    let rev = if pending {
        value["pending_avatar"].as_str()
    } else {
        None
    };
    Some((
        value["id"].as_str()?,
        rev.or_else(|| value["avatar"].as_str())?,
    ))
}

fn photo(a: &Account, other: bool, pending: bool) -> Option<&egui::TextureHandle> {
    let (id, revision) = picture_key(a, other, pending)?;
    a.matching_picture(id, revision)
}

fn request_photo(a: &mut Account, other: bool, pending: bool) {
    if let Some((id, revision)) = picture_key(a, other, pending)
        && (a.image_for != id || a.image_revision != revision)
    {
        a.picture(id.to_owned(), revision.to_owned());
    }
}

fn owner(ui: &mut Ui, v: &mut View<'_>) {
    let ctx = ui.ctx().clone();
    let a = &mut v.views.account;
    let online = !a.me.is_null();
    if !online && !a.local_loaded {
        use base64::Engine as _;
        a.local_loaded = true;
        a.local_image =
            v.s.field("localProfilePicture")
                .as_str()
                .filter(|s| s.len() <= 88000)
                .and_then(|s| base64::engine::general_purpose::STANDARD.decode(s).ok())
                .and_then(|p| crate::accounts::decode_picture(&p))
                .map(|image| {
                    ctx.load_texture("Local profile picture", image, egui::TextureOptions::LINEAR)
                });
    }
    let mut visitor = false;
    ui.horizontal_wrapped(|ui| {
        if ui
            .selectable_label(v.views.profile.edit, "Edit profile")
            .clicked()
        {
            v.views.profile.edit = !v.views.profile.edit;
        }
        if online {
            if ui
                .selectable_label(v.views.profile.sharing, "Sharing")
                .clicked()
            {
                v.views.profile.sharing = !v.views.profile.sharing;
            }
            visitor = ui::btn(ui, "View as visitor").clicked();
        }
    });
    if visitor {
        v.go(Route::ProfilePreview);
        return;
    }
    ui.add_space(8.);
    let a = &mut v.views.account;
    if online {
        request_photo(a, false, true);
        let caption = if a.me["public"] == true {
            "PUBLIC PROFILE"
        } else {
            "PRIVATE PROFILE"
        };
        face::hero(
            ui,
            a.me["handle"].as_str().unwrap_or("My Profile"),
            caption,
            photo(a, false, true),
            a.me["summary"]["total"].as_u64(),
        );
        let busy = a.busy;
        if v.views.profile.edit {
            ui.add_space(16.);
            ui.add_enabled_ui(!busy, |ui| editor(ui, v));
        }
        if v.views.profile.sharing {
            ui.add_space(16.);
            ui.add_enabled_ui(!busy, |ui| sharing(ui, v));
        }
        face::statistics(ui, &v.views.account.me["summary"]);
    } else {
        let name =
            v.s.field("localProfileName")
                .as_str()
                .filter(|name| !name.trim().is_empty())
                .unwrap_or("My Profile");
        face::hero(ui, name, "LOCAL PROFILE", a.local_image.as_ref(), None);
        ui.add_space(16.);
        offline_and_auth(ui, v);
    }
}

fn offline_and_auth(ui: &mut Ui, v: &mut View<'_>) {
    let a = &mut v.views.account;
    let ctx = ui.ctx().clone();
    if v.views.profile.edit && !a.recovery && !a.authenticator {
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
        if a.local_image.is_some() {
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
    }
    if a.enabled && a.worker.is_none() && ui::btn(ui, "Online accounts").clicked() {
        a.connect(&ctx);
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
        }
    });
}

fn people(ui: &mut Ui, v: &mut View<'_>) {
    crate::screens::heading(ui, "People", "");
    let a = &mut v.views.account;
    let mut find = false;
    ui.horizontal_wrapped(|ui| {
        let response = ui.add(
            TextEdit::singleline(&mut a.lookup)
                .hint_text("Find by username")
                .desired_width(ui.available_width().min(342.))
                .char_limit(25),
        );
        let enter = response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        find = ui
            .add_enabled(
                !a.busy && !a.lookup.trim().is_empty(),
                egui::Button::new("Find"),
            )
            .clicked()
            || enter;
    });
    let lookup = a.lookup.trim().trim_start_matches('@').to_owned();
    let show_demo = v
        .views
        .profile
        .demo
        .as_ref()
        .filter(|_| demo::matches(&lookup));
    let mut destination = None;
    if find && !a.busy && !lookup.is_empty() {
        if show_demo.is_some() && lookup.eq_ignore_ascii_case(demo::HANDLE) {
            destination = Some(Route::ProfileDemo);
        } else if !a.me.is_null() && valid_handle(&lookup) {
            destination = Some(Route::PublicProfile(lookup.clone()));
        } else if show_demo.is_none() {
            a.note = if a.me.is_null() && a.enabled {
                "Sign in from My Profile to look up online profiles."
            } else {
                "No profiles match that username."
            }
            .into();
        }
    }
    ui.add_space(15.);
    ui.heading("Discover profiles");
    ui.separator();
    if let Some(demo) = show_demo
        && person_row(ui, demo::HANDLE, demo.picture.as_ref(), true)
    {
        destination = Some(Route::ProfileDemo);
    }
    if a.me.is_null() {
        if a.enabled {
            ui.label("Sign in from My Profile to browse online profiles.");
        }
    } else {
        if !a.directory_requested {
            let after = a.directory_after.clone();
            a.browse_profiles(&after);
        }
        let needle = lookup.to_ascii_lowercase();
        for handle in &a.directory {
            if handle.to_ascii_lowercase().contains(&needle) && person_row(ui, handle, None, false)
            {
                destination = Some(Route::PublicProfile(handle.clone()));
            }
        }
        if a.directory_requested && a.directory.is_empty() && !a.busy && a.note.is_empty() {
            ui.label("No discoverable profiles on this page.");
        }
        ui.add_enabled_ui(!a.busy, |ui| {
            ui.horizontal(|ui| {
                if ui::btn(ui, "Refresh directory").clicked() {
                    a.browse_profiles("");
                }
                if let Some(last) = a
                    .directory
                    .last()
                    .cloned()
                    .filter(|_| a.directory.len() == 20)
                    && ui::btn(ui, "Next page").clicked()
                {
                    a.browse_profiles(&last);
                }
            });
        });
    }
    if let Some(route) = destination {
        v.go(route);
    }
}

fn person_row(ui: &mut Ui, name: &str, picture: Option<&egui::TextureHandle>, demo: bool) -> bool {
    let (bounds, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), 70.), egui::Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), name));
    if response.hovered() || response.has_focus() {
        ui.painter().rect_filled(bounds, 2., pal().panel);
    }
    let mut content = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(bounds.shrink2(vec2(10., 8.)))
            .layout(Layout::left_to_right(Align::Center)),
    );
    face::avatar(&mut content, picture, 50.);
    content.add_space(6.);
    content.vertical_centered_justified(|ui| {
        ui.with_layout(Layout::top_down(Align::Min), |ui| {
            ui.label(RichText::new(name).strong().size(16.).color(pal().text));
            if demo {
                ui.label(hud("DEMO PROFILE", 9.).color(pal().muted));
            }
        });
    });
    ui.painter().text(
        egui::pos2(bounds.right() - 15., bounds.center().y),
        egui::Align2::RIGHT_CENTER,
        "→",
        crate::theme::font("HUD", 14.),
        pal().muted,
    );
    ui.separator();
    response.clicked()
}

fn public_profile(ui: &mut Ui, v: &mut View<'_>, handle: &str) {
    back(ui, v, "← People", Route::People);
    let a = &mut v.views.account;
    if a.me.is_null() {
        ui.label("Sign in from My Profile to view online profiles.");
        return;
    }
    if !a.other["handle"]
        .as_str()
        .is_some_and(|name| name.eq_ignore_ascii_case(handle))
    {
        if !a.requested_handle.eq_ignore_ascii_case(handle) {
            a.find_profile(handle);
        } else if !a.busy && ui::btn(ui, "Try profile again").clicked() {
            a.find_profile(handle);
        }
        return;
    }
    request_photo(a, true, false);
    let summary = &a.other["summary"];
    face::hero(
        ui,
        a.other["handle"].as_str().unwrap_or(handle),
        "PUBLIC PROFILE",
        photo(a, true, false),
        summary["total"].as_u64(),
    );
    face::statistics(ui, summary);
    if a.other["id"] != a.me["id"] {
        ui.add_space(12.);
        ui.menu_button("Report profile", |ui| {
            for (kind, label) in [("avatar", "Picture"), ("handle", "Username"), ("profile", "Profile")] {
                if kind == "avatar" && a.other["avatar"].is_null() { continue; }
                ui.menu_button(label, |ui| {
                    for (reason, label) in [("hate", "Hateful content"), ("sexual", "Sexual content"), ("violence", "Violent content"), ("impersonation", "Impersonation"), ("other", "Other")] {
                        if ui.button(label).clicked() {
                            a.rpc("report", json!({"handle":handle,"kind":kind,"reason":reason,"avatar":a.other["avatar"]}));
                            ui.close();
                        }
                    }
                });
            }
        });
    }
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
    let public = a.me["public"] == true;
    ui.label(if public {
        "Public to signed-in String users"
    } else {
        "Private"
    });
    if public {
        let mut listed = a.me["discoverable"] == true;
        if ui
            .checkbox(&mut listed, "List my profile in People")
            .changed()
        {
            a.rpc("visibility", json!({"public":true,"discoverable":listed}));
        }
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

fn sharing(ui: &mut Ui, v: &mut View<'_>) {
    let a = &mut v.views.account;
    let public = a.me["public"] == true;
    ui.heading("Shared listening statistics");
    if a.removal_pending(v.s) {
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
        if let Some(total) = preview["total"].as_u64() {
            ui.label(format!("{total} min total"));
        }
        face::statistics(ui, preview);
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
}

pub(crate) mod smoke {
    use super::{Route, demo};
    use crate::smoke::Case;

    pub const CASES: [Case; 2] = [
        Case {
            name: "profile-people-search",
            prepare: |v| {
                v.views.account.lookup = "@TesterKitty".into();
                v.go(Route::People);
            },
            ready: |v| {
                v.views.history.current == Route::People
                    && v.views.profile.demo.is_some()
                    && demo::matches(&v.views.account.lookup)
            },
        },
        Case {
            name: "profile-testerkitty",
            prepare: |v| v.go(Route::ProfileDemo),
            ready: |v| {
                v.views.history.current == Route::ProfileDemo
                    && v.views.profile.demo.as_ref().is_some_and(|demo| {
                        demo.picture.is_some()
                            && demo.tracks.len() == 3
                            && demo.tracks.iter().all(|track| track.minutes == 7_200)
                    })
                    && v.views.account.worker.is_none()
            },
        },
    ];
}
