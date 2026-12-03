//! Profiles: your own (on this PC, or online), People to find other listeners, and their profiles. Each opens on the
//! listener's record half out of its sleeve (`face`), and the forms are String's own panels.
mod demo;
mod face;

use crate::{
    accounts::{Account, Action, Photo, summary},
    route::{Route, valid_handle},
    theme::{Tint, edge_or, font, mono, pal, tone},
    ui::{
        self, glyph,
        panel::{self, Btn, Kind},
    },
    view::View,
};
use egui::{
    Align, Align2, Color32, Context, Frame, Id, Key, Label, Layout, Margin, Rect, Response, Sense,
    StrokeKind, TextEdit, Ui, pos2, vec2,
};
use face::{Identity, Standing};
use serde_json::{Value, json};
use std::path::Path;
use string_platform::files::Pick;

const IMAGES: &str = "Profile pictures|*.jpg;*.jpeg;*.png;*.webp";
/// Forms never stretch wider than this.
const FORM: f32 = 560.;

#[derive(Default)]
pub struct ProfileView {
    demo: Option<demo::Demo>,
    edit: bool,
    sharing: bool,
    /// Where the self-test scrolls the page to, once.
    scroll: Option<f32>,
    /// The self-test opens (true) or closes the top bar's menu, once.
    pub(crate) menu: Option<bool>,
    /// The page whose record was last drawn, and how long it had been in view (the self-test waits for it to settle).
    hero_seen: Option<(Route, f64)>,
    /// The profile page the account's note came up on (see `tie_note`).
    note_on: Option<Route>,
    /// The sign-in box was drawn last frame and says the account's note itself, beside its buttons: the page's top
    /// line, out of view below a small window's sleeve, then stays quiet.
    status_in_form: bool,
}

/// The account's note (an error, a word on what just happened) belongs to the profile page it came up on: going to
/// another page, the My profile / People switch included, clears it, so "Profile or picture unavailable." from a
/// search doesn't follow you to your own profile. A note that comes in while another screen is open waits for the
/// first profile page you open. `visible` is the page in view: none while Record or Lyrics covers it, which counts as
/// another screen. Run once a frame, after the account's results are in.
pub fn tie_note(
    account: &mut crate::accounts::Account,
    view: &mut ProfileView,
    visible: Option<&Route>,
) {
    if account.note.is_empty() {
        view.note_on = None;
        return;
    }
    match (&view.note_on, visible) {
        (Some(on), Some(current)) if on == current => {}
        (Some(_), _) => {
            account.note.clear();
            view.note_on = None;
        }
        (None, Some(current)) if is_profile_page(current) => view.note_on = Some(current.clone()),
        (None, _) => {}
    }
}

fn is_profile_page(route: &Route) -> bool {
    matches!(
        route,
        Route::Profile
            | Route::People
            | Route::PublicProfile(_)
            | Route::ProfileDemo
            | Route::ProfilePreview
    )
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
    let mut area = egui::ScrollArea::vertical()
        .id_salt("profile page")
        .auto_shrink(false);
    if let Some(offset) = v.views.profile.scroll.take() {
        area = area.vertical_scroll_offset(offset);
    }
    area.show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.;
        page(ui, v);
        ui.add_space(24.);
    });
    dialogs(ui.ctx(), v);
}

/// Seconds since this page's profile came into view (for the record sliding out of its sleeve).
fn age(ui: &Ui, view: &mut ProfileView, route: &Route) -> f64 {
    let age = super::motion::Motion::for_page(ui.ctx(), route)
        .age(ui.ctx(), Id::unique(("profile hero", route.path())));
    view.hero_seen = Some((route.clone(), age));
    age
}

/// The picture as covers are drawn: in colour, or tinted (Settings → Cover art).
fn shown(ctx: &Context, photo: Option<&Photo>, v: &View<'_>) -> Option<egui::TextureId> {
    photo.map(|p| p.texture(ctx, v.mono.then_some(v.tint)))
}

fn page(ui: &mut Ui, v: &mut View<'_>) {
    let route = v.views.history.current.clone();
    let own = matches!(route, Route::Profile | Route::ProfilePreview);
    header(ui, v, &route, own);
    if !std::mem::take(&mut v.views.profile.status_in_form) {
        status(ui, &v.views.account, v.tint);
    }
    if v.views.account.deletion_only() {
        restricted(ui, v);
        return;
    }
    match route {
        Route::People => people(ui, v),
        Route::PublicProfile(handle) => public_profile(ui, v, &handle),
        Route::ProfileDemo => demo_profile(ui, v),
        Route::ProfilePreview => preview(ui, v),
        _ => owner(ui, v),
    }
}

/// The page's title, and the switch between your profile and People.
fn header(ui: &mut Ui, v: &mut View<'_>, route: &Route, own: bool) {
    let online = !v.views.account.me.is_null();
    let (title, detail) = match route {
        Route::People => ("People", "find listeners by username".to_owned()),
        Route::PublicProfile(handle) => ("People", format!("@{handle}")),
        Route::ProfileDemo => ("People", format!("@{}", demo::HANDLE)),
        Route::ProfilePreview => ("Profile", "as other listeners see it".into()),
        _ if online => ("Profile", "your online profile".into()),
        _ => ("Profile", "on this PC".into()),
    };
    ui.horizontal(|ui| {
        super::library::heading(ui, title, &detail);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let tabs = [("profile", "My profile"), ("people", "People")];
            match panel::seg(ui, &tabs, if own { "profile" } else { "people" }, v.tint) {
                Some("profile") => v.go(Route::Profile),
                Some("people") => v.go(Route::People),
                _ => {}
            }
        });
    });
    ui.add_space(24.);
}

/// What the online account last said, or that it is busy: a turning mark while it works, a diamond for news.
fn status(ui: &mut Ui, a: &Account, tint: Tint) {
    if a.note.is_empty() && !a.busy {
        return;
    }
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(18., 18.), Sense::hover());
        let p = ui.painter();
        let c = r.center();
        if a.busy {
            let t = ui.input(|i| i.time) as f32 * 4.2;
            let points: Vec<_> = (0..=20)
                .map(|i| c + egui::Vec2::angled(t + i as f32 * 0.24) * 6.)
                .collect();
            p.add(egui::Shape::line(points, (1.6, tint.ink(0.9))));
            ui.ctx().request_repaint();
        } else {
            let d = 3.6;
            ui::glow(
                p,
                Rect::from_center_size(c, egui::Vec2::splat(7.)),
                3.,
                9.,
                tint.ink(0.8),
            );
            p.add(egui::Shape::convex_polygon(
                vec![
                    c - vec2(0., d),
                    c + vec2(d, 0.),
                    c + vec2(0., d),
                    c - vec2(d, 0.),
                ],
                tint.ink(1.),
                egui::Stroke::NONE,
            ));
        }
        ui.add_space(6.);
        let text = if a.note.is_empty() {
            "Working…"
        } else {
            a.note.as_str()
        };
        ui.add(Label::new(mono(text, 11.5).color(pal().secondary)).wrap());
    });
    ui.add_space(16.);
}

/// A text box in String's look, at most `limit` characters.
fn field(
    ui: &mut Ui,
    text: &mut String,
    hint: &str,
    secret: bool,
    limit: usize,
    width: f32,
) -> Response {
    let response = ui.add(
        TextEdit::singleline(text)
            .password(secret)
            .char_limit(limit)
            .frame(
                Frame::new()
                    .fill(panel::black(0.5))
                    .inner_margin(Margin::symmetric(13, 0)),
            )
            .font(font("UI", 13.5))
            .text_color(pal().text)
            .hint_text(
                egui::RichText::new(hint)
                    .font(font("UI", 13.5))
                    .color(pal().faint),
            )
            .desired_width(width)
            .min_size(vec2(0., 40.))
            .align(Align2::LEFT_CENTER),
    );
    let tint = ui::tint(ui.ctx());
    if response.has_focus() {
        ui.painter().rect_stroke(
            response.rect.expand(1.5),
            0,
            (3., tint.ink(0.08)),
            StrokeKind::Middle,
        );
    }
    ui.painter().rect_stroke(
        response.rect,
        0,
        (
            1.,
            if response.has_focus() {
                tint.ink(0.6)
            } else {
                pal().hair2
            },
        ),
        StrokeKind::Inside,
    );
    response
}

/// True when Enter was pressed in `response`'s box.
fn entered(ui: &Ui, response: &Response) -> bool {
    response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))
}

/// A label over a field or buttons: room above it to part it from what came before.
fn lbl(ui: &mut Ui, text: &str) {
    ui.add_space(18.);
    panel::lbl(ui, text);
    ui.add_space(8.);
}

/// A row of buttons under a field or text.
fn buttons<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.add_space(14.);
    row(ui, add)
}

/// A row of buttons, right under its label.
fn row<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8., 8.);
        add(ui)
    })
    .inner
}

/// A panel no wider than a form, at the left of the page.
fn form_panel<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let w = ui.available_width().min(FORM);
    let out = ui
        .allocate_ui_with_layout(vec2(w, 0.), Layout::top_down(Align::Min), |ui| {
            ui.set_width(w);
            panel::panel(ui, 0., add).0
        })
        .inner;
    ui.add_space(18.);
    out
}

/// Small print in a panel.
fn say(ui: &mut Ui, text: &str) {
    ui.add(Label::new(panel::body(text)).wrap());
}

fn back(ui: &mut Ui, v: &mut View<'_>, label: &str, route: Route) {
    if Btn::new(label, v.tint)
        .icon("back")
        .kind(Kind::Ghost)
        .sm()
        .show(ui)
        .clicked()
    {
        v.go(route);
    }
    ui.add_space(14.);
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

fn photo(a: &Account, other: bool, pending: bool) -> Option<&Photo> {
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

/// The confirmations: each a String dialog over the page while its question is open.
fn dialogs(ctx: &Context, v: &mut View<'_>) {
    let tint = v.tint;
    let a = &mut v.views.account;
    if a.busy {
        return;
    }
    if a.private_confirm {
        let text = format!(
            "@{} will be visible to signed-in String listeners who know your username.",
            a.me["handle"].as_str().unwrap_or_default()
        );
        if let Some(yes) = panel::ask(
            ctx,
            "Make your profile public?",
            &text,
            "Make public",
            false,
            tint,
        ) {
            if yes {
                a.rpc("visibility", json!({"public":true}));
            }
            a.private_confirm = false;
        }
    } else if a.takeover {
        if let Some(yes) = panel::ask(
            ctx,
            "Publish from this PC?",
            "This PC will publish future updates. It will replace any previous publishing device.",
            "Publish from this PC",
            false,
            tint,
        ) {
            if yes {
                a.select_device(true);
            }
            a.takeover = false;
        }
    } else if a.delete_confirm {
        let (answer, closed) = panel::dialog(
            ctx,
            "delete account",
            "Delete your online account?",
            tint,
            |ui| {
                say(
                    ui,
                    "Delete your online profile, pictures and shared statistics. Your local library stays on this PC.",
                );
                lbl(ui, "Current password");
                field(ui, &mut a.password, "", true, 256, ui.available_width());
                ui.add_space(16.);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let delete = Btn::new("Permanently delete account", tint)
                        .kind(Kind::Danger)
                        .enabled(!a.password.is_empty())
                        .show(ui);
                    let cancel = Btn::new("Cancel", tint).kind(Kind::Ghost).show(ui);
                    if cancel.clicked() {
                        Some(false)
                    } else if delete.clicked() {
                        Some(true)
                    } else {
                        None
                    }
                })
                .inner
            },
        );
        match answer.or(closed.then_some(false)) {
            Some(true) => {
                let entered = std::mem::take(&mut a.password);
                a.send(Action::Delete(entered));
                a.delete_confirm = false;
            }
            Some(false) => {
                a.delete_confirm = false;
                a.password.clear();
            }
            None => {}
        }
    }
}

/// An account that can only be deleted or signed out of.
fn restricted(ui: &mut Ui, v: &mut View<'_>) {
    let tint = v.tint;
    let a = &mut v.views.account;
    let deleting = a.me["state"] == "deleting";
    form_panel(ui, |ui| {
        panel::panel_h(
            ui,
            if deleting {
                "Finish account deletion"
            } else {
                "Profile access restricted"
            },
            "your profile is hidden",
            tint,
        );
        say(
            ui,
            if deleting {
                "Enter your current password to finish removing your account."
            } else {
                "You can sign out or permanently delete your account."
            },
        );
        let busy = a.busy;
        ui.add_enabled_ui(!busy, |ui| {
            lbl(ui, "Current password");
            field(ui, &mut a.password, "", true, 256, ui.available_width());
            let button = if deleting {
                "Finish deletion"
            } else {
                "Permanently delete account"
            };
            let (delete, out) = buttons(ui, |ui| {
                let delete = Btn::new(button, tint)
                    .kind(Kind::Danger)
                    .enabled(!a.password.is_empty())
                    .show(ui)
                    .clicked();
                let out = Btn::new("Sign out", tint)
                    .icon("power")
                    .kind(Kind::Ghost)
                    .show(ui)
                    .clicked();
                (delete, out)
            });
            if delete {
                let password = std::mem::take(&mut a.password);
                a.send(Action::Delete(password));
            }
            if out {
                a.send(Action::SignOut);
            }
        });
    });
}

fn owner(ui: &mut Ui, v: &mut View<'_>) {
    let ctx = ui.ctx().clone();
    let tint = v.tint;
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
                .map(|image| Photo::load(&ctx, "Local profile picture", image));
    }
    let age = age(ui, &mut v.views.profile, &Route::Profile);
    let mut visitor = false;
    if online {
        request_photo(a, false, true);
        let picture = shown(&ctx, photo(&v.views.account, false, true), v);
        let me = &v.views.account.me;
        let public = me["public"] == true;
        let tracks = face::shared_songs(&me["summary"]);
        let note = if !public {
            "only you can see it"
        } else if me["discoverable"] == true {
            "listed in People"
        } else {
            "found by username"
        };
        let who = Identity {
            name: me["handle"].as_str().unwrap_or("My Profile"),
            standing: if public {
                Standing::Public
            } else {
                Standing::Private
            },
            note,
            photo: picture,
            total: me["summary"]["total"].as_u64(),
            tracks: &tracks,
            age,
        };
        let view = &mut v.views.profile;
        face::hero(ui, &who, tint, |ui| {
            if face::toggle(ui, "Edit profile", "pencil", view.edit, tint).clicked() {
                view.edit = !view.edit;
            }
            if face::toggle(ui, "Sharing", "sliders", view.sharing, tint).clicked() {
                view.sharing = !view.sharing;
            }
            visitor = Btn::new("View as visitor", tint)
                .icon("user")
                .kind(Kind::Ghost)
                .show(ui)
                .clicked();
        });
        ui.add_space(26.);
        if visitor {
            v.go(Route::ProfilePreview);
            return;
        }
        let busy = v.views.account.busy;
        let (edit, sharing) = (v.views.profile.edit, v.views.profile.sharing);
        if edit || sharing {
            let w = ui.available_width();
            if edit && sharing && w >= 900. {
                let cw = ((w - 18.) / 2.).floor();
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 18.;
                    for (i, draw) in [editor as fn(&mut Ui, &mut View<'_>), sharing_panel]
                        .into_iter()
                        .enumerate()
                    {
                        ui.allocate_ui_with_layout(
                            vec2(cw, 0.),
                            Layout::top_down(Align::Min),
                            |ui| {
                                ui.set_width(cw);
                                ui.push_id(i, |ui| {
                                    panel::panel(ui, 0., |ui| {
                                        ui.add_enabled_ui(!busy, |ui| draw(ui, v))
                                    });
                                });
                            },
                        );
                    }
                });
                ui.add_space(18.);
            } else {
                if edit {
                    form_panel(ui, |ui| ui.add_enabled_ui(!busy, |ui| editor(ui, v)));
                }
                if sharing {
                    form_panel(ui, |ui| ui.add_enabled_ui(!busy, |ui| sharing_panel(ui, v)));
                }
            }
            if sharing && let Some(preview) = v.views.account.preview.clone() {
                section(ui, "Preview", "what other listeners will see", tint);
                let tracks = face::shared_songs(&preview);
                face::statistics(ui, &preview, &tracks, tint, false, true, false);
                ui.add_space(10.);
                section(ui, "Shared now", "what other listeners see today", tint);
            }
        }
        let me = &v.views.account.me;
        let tracks = face::shared_songs(&me["summary"]);
        face::statistics(ui, &me["summary"], &tracks, tint, true, false, true);
    } else {
        face::unlight(&ctx);
        let picture = shown(&ctx, v.views.account.local_image.as_ref(), v);
        let name =
            v.s.field("localProfileName")
                .as_str()
                .filter(|name| !name.trim().is_empty())
                .unwrap_or("My Profile")
                .to_owned();
        let view = &mut v.views.profile;
        let who = Identity {
            name: &name,
            standing: Standing::Local,
            note: "on this PC only",
            photo: picture,
            total: None,
            tracks: &[],
            age,
        };
        face::hero(ui, &who, tint, |ui| {
            if face::toggle(ui, "Edit profile", "pencil", view.edit, tint).clicked() {
                view.edit = !view.edit;
            }
        });
        ui.add_space(26.);
        offline_and_auth(ui, v);
    }
}

/// A caption line between parts of a page: its name, a rule, and a note.
fn section(ui: &mut Ui, title: &str, note: &str, tint: Tint) {
    ui.add_space(4.);
    panel::panel_h(ui, title, note, tint);
}

fn offline_and_auth(ui: &mut Ui, v: &mut View<'_>) {
    let tint = v.tint;
    let ctx = ui.ctx().clone();
    let a = &v.views.account;
    if v.views.profile.edit && !a.recovery && !a.authenticator {
        form_panel(ui, |ui| local_editor(ui, v, &ctx));
    }
    let a = &mut v.views.account;
    if !a.enabled {
        return;
    }
    let in_form = &mut v.views.profile.status_in_form;
    let busy = a.busy;
    form_panel(ui, |ui| {
        panel::panel_h(ui, "Online profile", "optional · private by default", tint);
        if a.worker.is_none() {
            say(
                ui,
                "Share a username, a picture and the listening stats you pick with other String listeners. Your music and play history stay on this PC.",
            );
            if buttons(ui, |ui| {
                Btn::new("Online accounts", tint)
                    .icon("globe")
                    .kind(Kind::Primary)
                    .show(ui)
                    .clicked()
            }) {
                a.connect(&ctx);
            }
            return;
        }
        ui.add_enabled_ui(!busy, |ui| {
            if a.authenticator {
                say(
                    ui,
                    "Your account has an authenticator. Enter the code it shows now.",
                );
                lbl(ui, "Authenticator code");
                let code = field(ui, &mut a.code, "Six digits", true, 6, 180.);
                let submit = entered(ui, &code) && a.code.len() == 6;
                let (verify, cancel) = buttons(ui, |ui| {
                    let verify = Btn::new("Verify", tint)
                        .icon("check")
                        .kind(Kind::Primary)
                        .enabled(a.code.len() == 6)
                        .show(ui)
                        .clicked();
                    let cancel = Btn::new("Cancel sign-in", tint)
                        .kind(Kind::Ghost)
                        .show(ui)
                        .clicked();
                    (verify, cancel)
                });
                if verify || submit {
                    let code = std::mem::take(&mut a.code);
                    a.send(Action::VerifyAuthenticator(code));
                }
                if cancel {
                    a.send(Action::SignOut);
                }
            } else if a.recovery {
                say(ui, "Choose a new password for your account.");
                lbl(ui, "New password");
                let typed = field(ui, &mut a.password, "", true, 256, ui.available_width());
                let submit = entered(ui, &typed) && !a.password.is_empty();
                let save = buttons(ui, |ui| {
                    Btn::new("Save password", tint)
                        .icon("save")
                        .kind(Kind::Primary)
                        .enabled(!a.password.is_empty())
                        .show(ui)
                        .clicked()
                });
                if save || submit {
                    let entered = std::mem::take(&mut a.password);
                    a.send(Action::Password(entered));
                }
            } else if a.me.is_null() {
                form(ui, a, tint);
            }
        });
        *in_form = true;
        if !a.note.is_empty() || a.busy {
            ui.add_space(14.);
            status(ui, a, tint);
        }
    });
}

/// The local profile's name and picture.
fn local_editor(ui: &mut Ui, v: &mut View<'_>, ctx: &Context) {
    let tint = v.tint;
    panel::panel_h(ui, "Local profile", "kept on this PC", tint);
    lbl(ui, "Name");
    let mut name =
        v.s.field("localProfileName")
            .as_str()
            .unwrap_or_default()
            .to_owned();
    if field(
        ui,
        &mut name,
        "Local profile name",
        false,
        48,
        ui.available_width(),
    )
    .changed()
    {
        v.s.set_field("localProfileName", name.into());
    }
    lbl(ui, "Picture");
    let a = &mut v.views.account;
    let (choose, remove) = row(ui, |ui| {
        let choose = Btn::new("Choose local picture", tint)
            .icon("image")
            .sm()
            .enabled(!a.busy)
            .show(ui)
            .clicked();
        let remove = a.local_image.is_some()
            && Btn::new("Remove local picture", tint)
                .kind(Kind::Ghost)
                .sm()
                .show(ui)
                .clicked();
        (choose, remove)
    });
    if remove {
        a.local_image = None;
        v.s.set_field("localProfilePicture", Value::Null);
    }
    if choose {
        let pick = Pick {
            title: "Choose a local profile picture",
            start: None,
            multi: false,
        };
        if let Ok(paths) = v.platform.files().choose(&pick, Some(IMAGES))
            && let Some(path) = paths.into_iter().next()
        {
            a.choose_local(path, ctx);
        }
    }
}

fn people(ui: &mut Ui, v: &mut View<'_>) {
    let tint = v.tint;
    let a = &mut v.views.account;
    let mut find = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.;
        let response = field(
            ui,
            &mut a.lookup,
            "Find by username",
            false,
            25,
            (ui.available_width() - 110.).clamp(120., 380.),
        );
        let enter = entered(ui, &response);
        find = Btn::new("Find", tint)
            .icon("search")
            .kind(Kind::Primary)
            .enabled(!a.busy && !a.lookup.trim().is_empty())
            .show(ui)
            .clicked()
            || enter;
    });
    ui.add_space(8.);
    ui.label(mono("Usernames are 3 to 24 letters, digits or _.", 10.5).color(pal().faint));
    ui.add_space(24.);
    let lookup = a.lookup.trim().trim_start_matches('@').to_owned();
    let mono_photos = v.mono.then_some(v.tint);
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
    let ctx = ui.ctx().clone();
    panel::panel(ui, 0., |ui| {
        panel::panel_h(ui, "Discover", "profiles their owners listed", tint);
        let mut shown_any = false;
        if let Some(demo) = show_demo {
            shown_any = true;
            let picture = demo.picture.as_ref().map(|p| p.texture(&ctx, mono_photos));
            if person_row(
                ui,
                demo::HANDLE,
                picture,
                "Demo listener · on this PC",
                tint,
            ) {
                destination = Some(Route::ProfileDemo);
            }
        }
        if a.me.is_null() {
            if a.enabled {
                ui.add_space(8.);
                panel::empty_note(ui, "Sign in from My Profile to browse online profiles");
                shown_any = true;
            }
        } else {
            if !a.directory_requested {
                let after = a.directory_after.clone();
                a.browse_profiles(&after);
            }
            let needle = lookup.to_ascii_lowercase();
            for handle in &a.directory {
                if handle.to_ascii_lowercase().contains(&needle) {
                    shown_any = true;
                    if person_row(ui, handle, None, "Listed profile", tint) {
                        destination = Some(Route::PublicProfile(handle.clone()));
                    }
                }
            }
            if a.directory_requested && a.directory.is_empty() && !a.busy && a.note.is_empty() {
                panel::empty_note(ui, "No discoverable profiles on this page");
                shown_any = true;
            }
            ui.add_enabled_ui(!a.busy, |ui| {
                let (refresh, next) = buttons(ui, |ui| {
                    let refresh = Btn::new("Refresh directory", tint)
                        .icon("reload")
                        .kind(Kind::Ghost)
                        .sm()
                        .show(ui)
                        .clicked();
                    let next = a.directory.len() == 20
                        && Btn::new("Next page", tint)
                            .icon("fwd")
                            .sm()
                            .show(ui)
                            .clicked();
                    (refresh, next)
                });
                if refresh {
                    a.browse_profiles("");
                }
                if next && let Some(last) = a.directory.last().cloned() {
                    a.browse_profiles(&last);
                }
            });
        }
        if !shown_any {
            panel::empty_note(ui, "No profiles to show");
        }
    });
    if let Some(route) = destination {
        v.go(route);
    }
}

/// A listener in People: their sleeve and record, their name and a word on them; the whole row opens the profile.
fn person_row(
    ui: &mut Ui,
    name: &str,
    picture: Option<egui::TextureId>,
    about: &str,
    tint: Tint,
) -> bool {
    let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), 72.), Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), name));
    let hot = response.hovered() || response.has_focus();
    if hot {
        ui.painter().rect_filled(r, 0, tint.ink(0.05));
        ui.painter()
            .vline(r.left(), r.y_range(), (2., tint.ink(0.8)));
    }
    let s = 46.;
    face::mark(
        ui,
        Rect::from_min_size(pos2(r.left() + 12., r.center().y - s / 2.), vec2(s, s)),
        picture,
        name,
    );
    let p = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
    let x = r.left() + 12. + s * 1.62 + 18.;
    let w = r.right() - 48. - x;
    ui::label(
        &p,
        Rect::from_min_size(pos2(x, r.top() + 15.), vec2(w, 23.)),
        name,
        "Strong",
        16.,
        pal().text,
    );
    ui::spaced(
        &p,
        Rect::from_min_size(pos2(x, r.top() + 41.), vec2(w, 14.)),
        &about.to_uppercase(),
        "HUD",
        9.5,
        1.6,
        if hot { tint.ink(1.) } else { pal().faint },
        Align2::LEFT_CENTER,
    );
    glyph::draw(
        &p,
        Rect::from_center_size(pos2(r.right() - 24., r.center().y), vec2(16., 16.)),
        "fwd",
        if hot { pal().text } else { pal().faint },
    );
    p.hline(r.x_range(), r.bottom() - 0.5, (1., pal().hair));
    response.clicked()
}

fn public_profile(ui: &mut Ui, v: &mut View<'_>, handle: &str) {
    // The lit band stays as the tracklist below last set it: forgetting it here would make the tracklist set it
    // again, and ask for another frame, every frame the pointer rests on a song.
    back(ui, v, "People", Route::People);
    let tint = v.tint;
    let a = &mut v.views.account;
    if a.me.is_null() {
        panel::empty_note(ui, "Sign in from My Profile to view online profiles");
        return;
    }
    if !a.other["handle"]
        .as_str()
        .is_some_and(|name| name.eq_ignore_ascii_case(handle))
    {
        if !a.requested_handle.eq_ignore_ascii_case(handle) {
            a.find_profile(handle);
        } else if !a.busy
            && Btn::new("Try profile again", tint)
                .icon("reload")
                .show(ui)
                .clicked()
        {
            a.find_profile(handle);
        }
        return;
    }
    request_photo(a, true, false);
    let ctx = ui.ctx().clone();
    let age = age(
        ui,
        &mut v.views.profile,
        &Route::PublicProfile(handle.to_owned()),
    );
    let picture = shown(&ctx, photo(&v.views.account, true, false), v);
    let a = &v.views.account;
    let summary = if face::is_endless(handle) {
        std::borrow::Cow::Owned(face::endless_summary(&a.other["summary"]))
    } else {
        std::borrow::Cow::Borrowed(&a.other["summary"])
    };
    let summary = summary.as_ref();
    let tracks = face::shared_songs(summary);
    let reportable = a.other["id"] != a.me["id"];
    let has_avatar = !a.other["avatar"].is_null();
    let who = Identity {
        name: a.other["handle"].as_str().unwrap_or(handle),
        standing: Standing::Public,
        note: "",
        photo: picture,
        total: summary["total"].as_u64(),
        tracks: &tracks,
        age,
    };
    let mut report = None;
    face::hero(ui, &who, tint, |ui| {
        if !reportable {
            return;
        }
        let menu = Btn::new("Report profile", tint)
            .icon("flag")
            .kind(Kind::Ghost)
            .sm()
            .show(ui);
        egui::Popup::menu(&menu).show(|ui| {
            for (kind, label) in [
                ("avatar", "Picture"),
                ("handle", "Username"),
                ("profile", "Profile"),
            ] {
                if kind == "avatar" && !has_avatar {
                    continue;
                }
                ui.menu_button(label, |ui| {
                    for (reason, label) in [
                        ("hate", "Hateful content"),
                        ("sexual", "Sexual content"),
                        ("violence", "Violent content"),
                        ("impersonation", "Impersonation"),
                        ("other", "Other"),
                    ] {
                        if ui.button(label).clicked() {
                            report = Some((kind, reason));
                            ui.close();
                        }
                    }
                });
            }
        });
    });
    ui.add_space(26.);
    face::statistics(ui, summary, &tracks, tint, true, false, false);
    if let Some((kind, reason)) = report {
        let a = &mut v.views.account;
        a.rpc(
            "report",
            json!({"handle":handle,"kind":kind,"reason":reason,"avatar":a.other["avatar"]}),
        );
    }
}

fn demo_profile(ui: &mut Ui, v: &mut View<'_>) {
    back(ui, v, "People", Route::People);
    let ctx = ui.ctx().clone();
    let tint = v.tint;
    let age = age(ui, &mut v.views.profile, &Route::ProfileDemo);
    let Some(demo) = &v.views.profile.demo else {
        panel::empty_note(ui, "The demo profile is unavailable");
        return;
    };
    let tracks = face::demo_songs(demo);
    let who = Identity {
        name: demo::HANDLE,
        standing: Standing::Demo,
        note: "made up, on this PC",
        photo: demo
            .picture
            .as_ref()
            .map(|p| p.texture(&ctx, v.mono.then_some(v.tint))),
        total: Some(tracks.iter().filter_map(|t| t.minutes).sum()),
        tracks: &tracks,
        age,
    };
    face::hero(ui, &who, tint, |_| {});
    ui.add_space(26.);
    let summary = json!({"songs": []});
    face::statistics(ui, &summary, &tracks, tint, true, false, false);
}

fn preview(ui: &mut Ui, v: &mut View<'_>) {
    back(ui, v, "My profile", Route::Profile);
    let tint = v.tint;
    let a = &mut v.views.account;
    if a.me.is_null() {
        panel::empty_note(ui, "Sign in to preview your online profile");
        return;
    }
    if a.me["public"] != true || a.me["state"] != "active" {
        panel::empty_note(ui, "Your profile is private: other listeners can't view it");
        return;
    }
    request_photo(a, false, false);
    let ctx = ui.ctx().clone();
    let age = age(ui, &mut v.views.profile, &Route::ProfilePreview);
    let picture = shown(&ctx, photo(&v.views.account, false, false), v);
    let me = &v.views.account.me;
    let summary = &me["summary"];
    let tracks = face::shared_songs(summary);
    let who = Identity {
        name: me["handle"].as_str().unwrap_or("My Profile"),
        standing: Standing::Preview,
        note: "what signed-in listeners see",
        photo: picture,
        total: summary["total"].as_u64(),
        tracks: &tracks,
        age,
    };
    face::hero(ui, &who, tint, |_| {});
    ui.add_space(26.);
    face::statistics(ui, summary, &tracks, tint, true, false, false);
}

fn form(ui: &mut Ui, a: &mut Account, tint: Tint) {
    ui.add_space(4.);
    let forms = [
        ("0", "Sign in"),
        ("1", "Create account"),
        ("2", "Reset password"),
        ("3", "Verify email"),
    ];
    let current = a.form.to_string();
    if let Some(pick) = panel::seg(ui, &forms, &current, tint)
        && let Ok(i) = pick.parse::<u8>()
    {
        a.password.clear();
        a.code.clear();
        a.form = i;
    }
    lbl(ui, "Email");
    field(
        ui,
        &mut a.email,
        "you@example.com",
        false,
        254,
        ui.available_width(),
    );
    let email = a.email.trim().to_owned();
    match a.form {
        0 | 1 => {
            let create = a.form == 1;
            lbl(ui, "Password");
            let hint = if create { "At least 12 characters" } else { "" };
            let typed = field(ui, &mut a.password, hint, true, 256, ui.available_width());
            let submit = entered(ui, &typed) && !a.password.is_empty();
            let label = if create { "Create account" } else { "Sign in" };
            let clicked = buttons(ui, |ui| {
                Btn::new(label, tint)
                    .kind(Kind::Primary)
                    .enabled(!a.password.is_empty())
                    .show(ui)
                    .clicked()
            });
            if clicked || submit {
                if !create {
                    let entered = std::mem::take(&mut a.password);
                    a.send(Action::SignIn(email, entered));
                } else if a.password.chars().count() < 12 {
                    a.note = "Use at least 12 characters.".into();
                } else {
                    let entered = std::mem::take(&mut a.password);
                    a.send(Action::SignUp(email, entered));
                }
            }
        }
        2 | 3 => {
            if a.form == 2 {
                if buttons(ui, |ui| {
                    Btn::new("Send recovery code", tint)
                        .icon("mail")
                        .sm()
                        .show(ui)
                        .clicked()
                }) {
                    a.send(Action::RequestReset(email.clone()));
                }
            }
            lbl(ui, "Code from your email");
            let typed = field(ui, &mut a.code, "", false, 8, 200.);
            let submit = entered(ui, &typed) && !a.code.is_empty();
            let clicked = buttons(ui, |ui| {
                Btn::new("Verify code", tint)
                    .icon("check")
                    .kind(Kind::Primary)
                    .enabled(!a.code.is_empty())
                    .show(ui)
                    .clicked()
            });
            if clicked || submit {
                let code = std::mem::take(&mut a.code);
                a.send(Action::Verify(email, code, a.form == 2));
            }
        }
        _ => {}
    }
}

/// Your online profile's username, picture, who can see it, and the account itself.
fn editor(ui: &mut Ui, v: &mut View<'_>) {
    let tint = v.tint;
    let a = &mut v.views.account;
    let handle = a.me["handle"].as_str().unwrap_or_default().to_owned();
    panel::panel_h(ui, "Profile", &format!("@{handle}"), tint);
    lbl(ui, "Username");
    let save = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.;
            field(
                ui,
                &mut a.handle,
                "Username",
                false,
                24,
                (ui.available_width() - 90.).max(120.),
            );
            Btn::new("Save", tint).show(ui).clicked()
        })
        .inner;
    if save {
        a.rpc("handle", json!({"handle":a.handle.trim()}));
    }
    lbl(ui, "Picture");
    let current = a.me["pending_avatar"]
        .as_str()
        .or_else(|| a.me["avatar"].as_str())
        .zip(a.me["id"].as_str())
        .map(|(rev, id)| (rev.to_owned(), id.to_owned()));
    let (choose, view, remove) = row(ui, |ui| {
        let choose = Btn::new("Choose picture", tint)
            .icon("image")
            .sm()
            .show(ui)
            .clicked();
        let (mut view, mut remove) = (false, false);
        if current.is_some() {
            view = Btn::new("View my picture", tint)
                .kind(Kind::Ghost)
                .sm()
                .show(ui)
                .clicked();
            remove = Btn::new("Remove picture", tint)
                .kind(Kind::Ghost)
                .sm()
                .show(ui)
                .clicked();
        }
        (choose, view, remove)
    });
    if choose {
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
    if let Some((rev, id)) = current {
        if view {
            a.picture(id, rev);
        }
        if remove {
            a.image = None;
            a.send(Action::RemoveAvatar);
        }
    }
    if !a.me["pending_avatar"].is_null() {
        ui.add_space(8.);
        panel::note(
            ui,
            "Your new picture waits for review before other listeners see it.",
        );
    }
    lbl(ui, "Who can see it");
    let public = a.me["public"] == true;
    let choice = [("private", "Private"), ("public", "Public")];
    match panel::seg(ui, &choice, if public { "public" } else { "private" }, tint) {
        Some("public") => a.private_confirm = true,
        Some("private") => a.set_consent(v.s, Vec::new(), true),
        _ => {}
    }
    ui.add_space(8.);
    panel::note(
        ui,
        if public {
            "Public to signed-in String users."
        } else {
            "Private: only you can see it."
        },
    );
    if public {
        let mut listed = a.me["discoverable"] == true;
        if panel::switch(ui, "List my profile in People", &mut listed, tint) {
            a.rpc("visibility", json!({"public":true,"discoverable":listed}));
        }
    }
    ui.add_space(12.);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.), Sense::hover());
    ui.painter()
        .hline(r.x_range(), r.center().y, (1., pal().hair2));
    let (refresh, out, delete) = buttons(ui, |ui| {
        let refresh = Btn::new("Refresh profile", tint)
            .icon("reload")
            .kind(Kind::Ghost)
            .sm()
            .show(ui)
            .clicked();
        let out = Btn::new("Sign out", tint)
            .icon("power")
            .kind(Kind::Ghost)
            .sm()
            .show(ui)
            .clicked();
        let delete = Btn::new("Delete account", tint)
            .kind(Kind::Danger)
            .sm()
            .show(ui)
            .clicked();
        (refresh, out, delete)
    });
    if refresh {
        a.rpc("self", json!({}));
    }
    if out {
        a.send(Action::SignOut);
    }
    if delete {
        a.delete_confirm = true;
    }
}

/// Which listening stats your profile shares, a preview of them, and the PC that publishes them.
fn sharing_panel(ui: &mut Ui, v: &mut View<'_>) {
    let tint = v.tint;
    let a = &mut v.views.account;
    let public = a.me["public"] == true;
    panel::panel_h(
        ui,
        "Shared listening statistics",
        "off until you pick",
        tint,
    );
    if a.removal_pending(v.s) {
        panel::note(
            ui,
            "Removal pending: String keeps asking the server until it's done.",
        );
    }
    for (key, label) in summary::FIELDS {
        let mut on = a.selection.iter().any(|field| field == key);
        if panel::switch(ui, label, &mut on, tint) {
            a.preview = None;
            if on {
                a.selection.push(key.into());
            } else {
                a.selection.retain(|field| field != key);
            }
        }
    }
    let (preview, save, remove) = buttons(ui, |ui| {
        let preview = Btn::new("Preview statistics", tint)
            .icon("chart")
            .sm()
            .show(ui)
            .clicked();
        let save = Btn::new("Save sharing choices", tint)
            .icon("save")
            .kind(Kind::Primary)
            .sm()
            .enabled(public && a.preview.is_some())
            .show(ui)
            .clicked();
        let remove = public
            && Btn::new("Remove shared statistics", tint)
                .kind(Kind::Ghost)
                .sm()
                .show(ui)
                .clicked();
        (preview, save, remove)
    });
    if preview {
        let source = summary::Source::capture(v.s, &a.selection);
        a.preview = Some(summary::build(&source, &a.selection));
    }
    if save {
        a.set_consent(v.s, a.selection.clone(), false);
    }
    if remove {
        a.selection.clear();
        a.preview = None;
        a.set_consent(v.s, Vec::new(), false);
    }
    ui.add_space(8.);
    if !public {
        panel::note(ui, "Make your profile public to share these.");
    } else if a.preview.is_none() {
        panel::note(
            ui,
            "Preview them first: you see exactly what will be shared before you save.",
        );
    }
    if a.me["fields"].as_array().is_some_and(|f| !f.is_empty()) {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.), Sense::hover());
        ui.painter()
            .hline(r.x_range(), r.center().y, (1., pal().hair2));
        if buttons(ui, |ui| {
            Btn::new("Publish from this PC", tint)
                .icon("upload")
                .sm()
                .show(ui)
                .clicked()
        }) {
            a.takeover = true;
        }
        ui.add_space(8.);
        panel::note(ui, "One PC keeps your shared stats up to date.");
    }
}

/// The top bar's menu: rows drawn like String's song menu.
pub fn menu_row(ui: &mut Ui, icon: &str, label: &str, tint: Tint) -> bool {
    let w = ui.available_width().clamp(180., 260.);
    let (r, res) = ui.allocate_exact_size(vec2(w, 34.), Sense::click());
    res.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label));
    let hot = res.hovered() || res.has_focus();
    let p = ui.painter();
    if hot {
        p.rect_filled(r, 0, tint.ink(0.1));
    }
    glyph::draw(
        p,
        Rect::from_min_size(pos2(r.left() + 12., r.center().y - 7.5), vec2(15., 15.)),
        icon,
        pal().muted,
    );
    ui::label(
        p,
        Rect::from_min_max(
            pos2(r.left() + 38., r.top()),
            pos2(r.right() - 12., r.bottom()),
        ),
        label,
        "UI",
        13.,
        if hot { pal().text } else { pal().secondary },
    );
    res.on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

/// The frame of the top bar's menu, as String's other menus.
pub fn menu_frame() -> Frame {
    Frame::new()
        .fill(tone(Color32::from_rgb(8, 8, 10)))
        .stroke((1., edge_or(pal().hair3)))
        .inner_margin(6)
        .shadow(egui::epaint::Shadow {
            offset: [0, 18],
            blur: 48,
            spread: 0,
            color: Color32::from_black_alpha(170),
        })
}

#[cfg(test)]
mod tests {
    use super::{ProfileView, Route, tie_note};
    use crate::accounts::Account;

    fn note(text: &str) -> (Account, ProfileView) {
        let mut account = Account::default();
        account.note = text.into();
        (account, ProfileView::default())
    }

    #[test]
    fn a_search_note_is_gone_once_you_switch_to_your_profile() {
        let (mut a, mut view) = note("Profile or picture unavailable.");
        let search = Route::PublicProfile("nobody_here".into());
        tie_note(&mut a, &mut view, Some(&search));
        tie_note(&mut a, &mut view, Some(&search));
        assert_eq!(
            a.note, "Profile or picture unavailable.",
            "it stays while you are on its page"
        );
        tie_note(&mut a, &mut view, Some(&Route::Profile));
        assert!(a.note.is_empty());
    }

    #[test]
    fn a_note_goes_when_you_leave_for_another_screen_and_come_back() {
        let (mut a, mut view) = note("No profiles match that username.");
        tie_note(&mut a, &mut view, Some(&Route::People));
        tie_note(&mut a, &mut view, Some(&Route::Songs));
        tie_note(&mut a, &mut view, Some(&Route::People));
        assert!(a.note.is_empty());
    }

    #[test]
    fn record_or_lyrics_over_the_page_counts_as_another_screen() {
        let (mut a, mut view) = note("Profile or picture unavailable.");
        tie_note(&mut a, &mut view, Some(&Route::People));
        tie_note(&mut a, &mut view, None);
        tie_note(&mut a, &mut view, Some(&Route::People));
        assert!(a.note.is_empty(), "gone once Record covered the page");

        let (mut a, mut view) = note("String accounts are temporarily unavailable.");
        tie_note(&mut a, &mut view, None);
        tie_note(&mut a, &mut view, None);
        assert_eq!(a.note, "String accounts are temporarily unavailable.");
        tie_note(&mut a, &mut view, Some(&Route::People));
        assert_eq!(
            a.note, "String accounts are temporarily unavailable.",
            "shown once a page is in view"
        );
    }

    #[test]
    fn a_note_from_elsewhere_waits_for_the_first_profile_page() {
        let (mut a, mut view) = note("String accounts are temporarily unavailable.");
        tie_note(&mut a, &mut view, Some(&Route::Home));
        tie_note(&mut a, &mut view, Some(&Route::Songs));
        tie_note(&mut a, &mut view, Some(&Route::Profile));
        assert_eq!(a.note, "String accounts are temporarily unavailable.");
        tie_note(&mut a, &mut view, Some(&Route::People));
        assert!(a.note.is_empty());
    }

    #[test]
    fn testing_kitty_listens_forever_and_nobody_else_does() {
        use super::face::{ENDLESS, endless_summary, is_endless};
        use serde_json::json;
        assert!(is_endless("testingkitty") && is_endless("TestingKitty"));
        assert!(!is_endless("TesterKitty") && !is_endless("TestingKitty2"));
        let shown =
            endless_summary(&json!({"total": 5, "periods": [1, 2, 3], "library": [1, 1, 1]}));
        assert_eq!(shown["total"], json!(ENDLESS));
        assert_eq!(shown["periods"], json!([ENDLESS, ENDLESS, ENDLESS]));
        assert_eq!(
            shown["library"],
            json!([1, 1, 1]),
            "the rest stays as shared"
        );
        let unshared = endless_summary(&json!({"songs": []}));
        assert!(unshared.get("total").is_none() && unshared.get("periods").is_none());
        assert_eq!(
            endless_summary(&serde_json::Value::Null),
            serde_json::Value::Null
        );
    }

    #[test]
    fn a_new_note_ties_to_the_page_it_comes_up_on() {
        let (mut a, mut view) = note("Profile or picture unavailable.");
        tie_note(&mut a, &mut view, Some(&Route::People));
        tie_note(&mut a, &mut view, Some(&Route::Profile));
        a.note = "Use at least 12 characters.".into();
        tie_note(&mut a, &mut view, Some(&Route::Profile));
        tie_note(&mut a, &mut view, Some(&Route::Profile));
        assert_eq!(a.note, "Use at least 12 characters.");
    }
}

pub(crate) mod smoke {
    use super::{Route, demo};
    use crate::smoke::Case;
    use crate::view::View;
    use serde_json::json;

    /// The page's record has slid all the way out of its sleeve.
    pub fn settled(v: &mut View<'_>) -> bool {
        matches!(&v.views.profile.hero_seen, Some((route, age)) if *route == v.views.history.current && *age > 1.2)
    }

    /// A made-up online profile for the self-test, never sent anywhere: the worker stays off.
    fn sign_in(v: &mut View<'_>, public: bool) {
        let a = &mut v.views.account;
        a.me = json!({
            "id": "00000000-0000-0000-0000-000000000001",
            "handle": "Quiet_Listener",
            "public": public,
            "discoverable": public,
            "state": "active",
            "avatar": "smoke",
            "fields": ["total", "songs", "artists", "albums", "periods", "library"],
            "summary": {
                "total": 21_960,
                "periods": [412, 2_210, 18_030],
                "library": [1_204, 96, 141],
                "songs": [["Glass Orbit", "Test Signal"], ["Northern Static", "Test Signal"], ["Low Tide", "Test Signal"], ["Ogg Song", "Vorbis Band"], ["Plain Wave", "Some Artist"]],
                "artists": [["Test Signal"], ["Vorbis Band"], ["Some Artist"], ["Uploader Name"], ["Unknown artist"]],
                "albums": [["Synthetic Weather", "Test Signal"], ["Album One", "Vorbis Band"], ["Loose Ends", "Some Artist"]]
            }
        });
        a.handle = "Quiet_Listener".into();
        a.selection = vec!["total".into(), "songs".into(), "periods".into()];
        a.image = v
            .views
            .profile
            .demo
            .as_ref()
            .and_then(|d| d.picture.clone());
        a.image_for = "00000000-0000-0000-0000-000000000001".into();
        a.image_revision = "smoke".into();
    }

    fn signed_out(v: &mut View<'_>) {
        let a = &mut v.views.account;
        a.me = serde_json::Value::Null;
        a.other = serde_json::Value::Null;
        a.image = None;
        a.image_for.clear();
        a.image_revision.clear();
        a.handle.clear();
        a.preview = None;
        a.selection.clear();
        a.private_confirm = false;
        v.views.profile.edit = false;
        v.views.profile.sharing = false;
    }

    pub const CASES: [Case; 10] = [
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
                    && settled(v)
            },
        },
        Case {
            name: "profile-online",
            prepare: |v| {
                sign_in(v, true);
                v.go(Route::Profile);
            },
            ready: |v| {
                v.views.history.current == Route::Profile
                    && !v.views.account.me.is_null()
                    && settled(v)
            },
        },
        Case {
            name: "profile-menu",
            prepare: |v| v.views.profile.menu = Some(true),
            ready: |v| v.views.profile.menu.is_none() && settled(v),
        },
        Case {
            name: "profile-online-lower",
            prepare: |v| {
                v.views.profile.menu = Some(false);
                v.views.profile.scroll = Some(420.);
            },
            ready: |v| {
                v.views.profile.menu.is_none() && v.views.profile.scroll.is_none() && settled(v)
            },
        },
        Case {
            name: "profile-online-edit",
            prepare: |v| {
                v.views.profile.edit = true;
                v.views.profile.sharing = true;
                v.views.profile.scroll = Some(0.);
            },
            ready: |v| v.views.profile.edit && v.views.profile.sharing && settled(v),
        },
        Case {
            name: "profile-visitor",
            prepare: |v| {
                v.views.profile.edit = false;
                v.views.profile.sharing = false;
                v.go(Route::ProfilePreview);
            },
            ready: |v| v.views.history.current == Route::ProfilePreview && settled(v),
        },
        Case {
            name: "profile-testingkitty",
            prepare: |v| {
                let a = &mut v.views.account;
                a.other = json!({
                    "id": "00000000-0000-0000-0000-000000000002",
                    "handle": "TestingKitty",
                    "avatar": "kitty",
                    "summary": {
                        "total": 9_999_999_999_u64,
                        "periods": [9_999_999_999_u64, 9_999_999_999_u64, 9_999_999_999_u64],
                        "library": [1, 1, 1],
                        "songs": [["Glass Orbit", "Test Signal"], ["Northern Static", "Test Signal"], ["Low Tide", "Test Signal"]],
                        "artists": [["Test Signal"]],
                        "albums": [["Synthetic Weather", "Test Signal"]]
                    }
                });
                a.requested_handle = "TestingKitty".into();
                a.image_for = "00000000-0000-0000-0000-000000000002".into();
                a.image_revision = "kitty".into();
                v.go(Route::PublicProfile("TestingKitty".into()));
            },
            ready: |v| {
                v.views.history.current == Route::PublicProfile("TestingKitty".into()) && settled(v)
            },
        },
        Case {
            name: "profile-private-ask",
            prepare: |v| {
                sign_in(v, false);
                v.views.profile.edit = true;
                v.views.account.private_confirm = true;
                v.go(Route::Profile);
            },
            ready: |v| {
                v.views.history.current == Route::Profile
                    && v.views.account.private_confirm
                    && settled(v)
            },
        },
        Case {
            name: "profile-local-edit",
            prepare: |v| {
                signed_out(v);
                v.views.profile.edit = true;
            },
            ready: |v| v.views.account.me.is_null() && v.views.profile.edit && settled(v),
        },
    ];
}
