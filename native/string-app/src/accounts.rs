mod credential;
#[cfg(test)]
mod hosted_test;
mod http;
mod removal;
pub(crate) mod summary;

use crate::playback::Session;
use crossbeam_channel::{Receiver, Sender, unbounded};
use egui::{Context, TextureHandle};
use http::{Client, Tokens};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub enum Action {
    Restore,
    SignIn(String, String),
    SignUp(String, String),
    RequestReset(String),
    Verify(String, String, bool),
    VerifyAuthenticator(String),
    Password(String),
    SignOut,
    Rpc(&'static str, Value),
    Sync(Box<summary::Source>, Vec<String>, Value, Value, String),
    Upload(PathBuf),
    LocalPicture(PathBuf),
    RemoveAvatar,
    Picture(String, String),
    Delete(String),
}

enum Feedback {
    Profile(Value),
    Result(Value),
    Directory(Vec<String>),
    Note(&'static str),
    Unchanged,
    Recovery,
    VerificationSent,
    Authenticator,
    SignedOut,
    Deleted,
    Picture(egui::ColorImage),
    LocalPicture(Vec<u8>),
}

struct Worker {
    api: Client,
    tokens: Option<(Tokens, Instant)>,
    scope: String,
    persistent: bool,
    pending_mfa: Option<PendingMfa>,
    recovering: bool,
}

struct PendingMfa {
    factor: String,
    tokens: Tokens,
    recovery: bool,
}

impl Worker {
    fn accept(&mut self, tokens: Tokens) -> bool {
        let saved = !self.persistent || credential::save(&self.scope, &tokens.refresh_token);
        if !saved {
            credential::clear(&self.scope);
        }
        let expires = Instant::now() + tokens.expiry();
        self.tokens = Some((tokens, expires));
        saved
    }

    fn refresh(&mut self, refresh: String) -> Result<(), String> {
        let tokens = self.api.auth(
            "/auth/v1/token?grant_type=refresh_token",
            json!({"refresh_token":refresh}),
        )?;
        if self.recovering {
            let expires = Instant::now() + tokens.expiry();
            self.tokens = Some((tokens, expires));
        } else {
            self.accept(tokens);
        }
        Ok(())
    }

    fn access(&mut self) -> Result<&str, String> {
        let Some((tokens, expires)) = &self.tokens else {
            return Err("Sign in first.".into());
        };
        if Instant::now() >= *expires {
            let token = tokens.refresh_token.clone();
            self.refresh(token)?;
        }
        Ok(&self.tokens.as_ref().unwrap().0.access_token)
    }

    fn profile(&mut self, op: &str, args: Value) -> Result<Feedback, String> {
        // Take the token out of the mutable borrow before making a request.
        let token = self.access()?.to_owned();
        let value = self.api.profile(&token, op, args)?;
        Ok(if op == "directory" {
            Feedback::Directory(
                value
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .filter(|handle| crate::route::valid_handle(handle))
                    .take(20)
                    .map(str::to_owned)
                    .collect(),
            )
        } else if op == "report" {
            Feedback::Note("Report sent.")
        } else if value.get("generation").is_some() {
            Feedback::Profile(value)
        } else {
            Feedback::Result(value)
        })
    }

    fn complete_sign_in(&mut self, tokens: Tokens, recovery: bool) -> Result<Feedback, String> {
        self.recovering = recovery;
        if recovery {
            let expires = Instant::now() + tokens.expiry();
            self.tokens = Some((tokens, expires));
            return Ok(Feedback::Recovery);
        }
        let saved = self.accept(tokens);
        let mut profile = self.profile("self", json!({}))?;
        if !saved && let Feedback::Profile(ref mut value) = profile {
            value["session_only"] = true.into();
        }
        Ok(profile)
    }

    fn start_sign_in(&mut self, tokens: Tokens, recovery: bool) -> Result<Feedback, String> {
        let factor = tokens.user["factors"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|f| f["factor_type"] == "totp" && f["status"] == "verified")
            .and_then(|f| f["id"].as_str())
            .map(str::to_owned);
        if let Some(factor) = factor {
            self.pending_mfa = Some(PendingMfa {
                factor,
                tokens,
                recovery,
            });
            return Ok(Feedback::Authenticator);
        }
        self.complete_sign_in(tokens, recovery)
    }

    fn verify_authenticator(&mut self, code: String) -> Result<Feedback, String> {
        if code.len() != 6 || !code.bytes().all(|b| b.is_ascii_digit()) {
            return Err("Enter the current six-digit authenticator code.".into());
        }
        let pending = self.pending_mfa.as_ref().ok_or("Sign in again.")?;
        let route = format!("/auth/v1/factors/{}", pending.factor);
        let access = Some(pending.tokens.access_token.as_str());
        let challenge = self
            .api
            .json("POST", &format!("{route}/challenge"), access, json!({}))?;
        let challenge = challenge["id"]
            .as_str()
            .ok_or("Invalid authenticator challenge.")?;
        let response = self.api.json(
            "POST",
            &format!("{route}/verify"),
            access,
            json!({"challenge_id":challenge,"code":code}),
        )?;
        let tokens =
            serde_json::from_value(response).map_err(|_| "Invalid authenticator response.")?;
        let recovery = pending.recovery;
        self.pending_mfa = None;
        self.complete_sign_in(tokens, recovery)
    }

    fn run(&mut self, action: Action) -> Result<Feedback, String> {
        match action {
            Action::Restore => {
                if let Some(refresh) = self
                    .persistent
                    .then(|| credential::load(&self.scope))
                    .flatten()
                {
                    self.refresh(refresh)?;
                    self.profile("self", json!({}))
                } else {
                    Ok(Feedback::SignedOut)
                }
            }
            Action::SignIn(email, password) => {
                let tokens = self.api.auth(
                    "/auth/v1/token?grant_type=password",
                    json!({"email":email,"password":password}),
                )?;
                self.start_sign_in(tokens, false)
            }
            Action::SignUp(email, password) => {
                self.api.json(
                    "POST",
                    "/auth/v1/signup",
                    None,
                    json!({"email":email,"password":password}),
                )?;
                Ok(Feedback::VerificationSent)
            }
            Action::RequestReset(email) => {
                // Use the same public response for unknown and registered email addresses.
                self.api.request_recovery(&email)?;
                Ok(Feedback::Note(
                    "If the account exists, String will send a recovery code.",
                ))
            }
            Action::Verify(email, token, recovery) => {
                let kind = if recovery { "recovery" } else { "signup" };
                let tokens = self.api.auth(
                    "/auth/v1/verify",
                    json!({"email":email,"token":token,"type":kind}),
                )?;
                self.start_sign_in(tokens, recovery)
            }
            Action::VerifyAuthenticator(code) => self.verify_authenticator(code),
            Action::Password(password) => {
                let token = self.access()?.to_owned();
                self.api.json(
                    "PUT",
                    "/auth/v1/user",
                    Some(&token),
                    json!({"password":password}),
                )?;
                self.recovering = false;
                if let Some((t, _)) = &self.tokens
                    && self.persistent
                {
                    credential::save(&self.scope, &t.refresh_token);
                }
                self.profile("self", json!({}))
            }
            Action::SignOut => {
                self.recovering = false;
                let pending = self.pending_mfa.take().map(|p| p.tokens.access_token);
                let token = self.tokens.take().map(|(t, _)| t.access_token).or(pending);
                if self.persistent {
                    credential::clear(&self.scope);
                }
                if let Some(token) = token {
                    let _ = self.api.json(
                        "POST",
                        "/auth/v1/logout?scope=local",
                        Some(&token),
                        json!({}),
                    );
                }
                Ok(Feedback::SignedOut)
            }
            Action::Rpc(op, args) => self.profile(op, args),
            Action::Sync(source, fields, acknowledged, generation, device) => {
                let payload = summary::build(&source, &fields);
                if payload == acknowledged {
                    Ok(Feedback::Unchanged)
                } else {
                    self.profile(
                        "sync",
                        json!({"summary":payload,"generation":generation,"device":device}),
                    )
                }
            }
            Action::Upload(path) => {
                let jpeg = prepare(&path)?;
                let token = self.access()?.to_owned();
                self.api.upload(&token, &jpeg)?;
                self.profile("self", json!({}))
            }
            Action::LocalPicture(path) => Ok(Feedback::LocalPicture(prepare(&path)?)),
            Action::RemoveAvatar => {
                let token = self.access()?.to_owned();
                self.api.json(
                    "POST",
                    "/functions/v1/profile-media?op=remove_avatar",
                    Some(&token),
                    json!({}),
                )?;
                self.profile("self", json!({}))
            }
            Action::Picture(owner, id) => {
                let token = self.access()?.to_owned();
                let image = self.api.avatar(&token, &owner, &id)?;
                Ok(Feedback::Picture(
                    decode_picture(&image).ok_or("Picture unavailable.")?,
                ))
            }
            Action::Delete(password) => {
                let token = self.access()?.to_owned();
                self.api.json(
                    "POST",
                    "/functions/v1/profile-media?op=delete",
                    Some(&token),
                    json!({"password":password}),
                )?;
                self.tokens = None;
                if self.persistent {
                    credential::clear(&self.scope);
                }
                Ok(Feedback::Deleted)
            }
        }
    }
}

pub(crate) fn decode_picture(bytes: &[u8]) -> Option<egui::ColorImage> {
    if bytes.len() > 65536 {
        return None;
    }
    let mut decoder =
        image::ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::Jpeg);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(256);
    limits.max_image_height = Some(256);
    limits.max_alloc = Some(512 * 1024);
    decoder.limits(limits);
    let picture = decoder.decode().ok()?.into_rgb8();
    Some(egui::ColorImage::from_rgb(
        [picture.width() as usize, picture.height() as usize],
        &picture,
    ))
}

pub(crate) fn prepare(path: &Path) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let fail = || "Use a static JPEG, PNG or WebP picture under 8 MiB.".to_owned();
    let mut source = Vec::new();
    std::fs::File::open(path)
        .map_err(|_| fail())?
        .take(8 * 1024 * 1024 + 1)
        .read_to_end(&mut source)
        .map_err(|_| fail())?;
    if source.len() > 8 * 1024 * 1024 {
        return Err(fail());
    }
    let format = image::guess_format(&source).map_err(|_| fail())?;
    if !matches!(
        format,
        image::ImageFormat::Jpeg | image::ImageFormat::Png | image::ImageFormat::WebP
    ) {
        return Err(fail());
    }
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(source), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(80 * 1024 * 1024);
    reader.limits(limits);
    let image = reader
        .decode()
        .map_err(|_| fail())?
        .resize_to_fill(256, 256, image::imageops::FilterType::Triangle)
        .into_rgb8();
    for quality in [85, 70, 55] {
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, quality)
            .encode_image(&image)
            .map_err(|_| fail())?;
        if jpeg.len() <= 65536 {
            return Ok(jpeg);
        }
    }
    Err(fail())
}

#[derive(Default)]
pub struct Account {
    pub worker: Option<Sender<Action>>,
    result: Option<Receiver<Result<Feedback, String>>>,
    pub busy: bool,
    pub note: String,
    pub me: Value,
    pub other: Value,
    pub directory: Vec<String>,
    pub directory_requested: bool,
    directory_at: Option<Instant>,
    pub directory_after: String,
    pub requested_handle: String,
    pub image: Option<TextureHandle>,
    pub image_for: String,
    pub image_revision: String,
    pub local_image: Option<TextureHandle>,
    pub local_loaded: bool,
    pub handle: String,
    pub email: String,
    pub password: String,
    pub code: String,
    pub lookup: String,
    pub form: u8,
    pub recovery: bool,
    pub authenticator: bool,
    pub private_confirm: bool,
    pub delete_confirm: bool,
    pub takeover: bool,
    pub selection: Vec<String>,
    pub preview: Option<Value>,
    pub last_lookup: Option<Instant>,
    next_sync: Option<Instant>,
    device: String,
    pub enabled: bool,
    restore_on_start: bool,
    pilot_scope: Option<String>,
}

impl Account {
    pub fn new(root: &Path, isolated: bool, pilot: bool) -> Self {
        let client = (!isolated).then(Client::configured).flatten();
        let pilot_scope = pilot.then(|| root.to_string_lossy().into_owned());
        Self {
            enabled: client.is_some(),
            restore_on_start: client.is_some_and(|c| {
                credential::load(&credential_scope(c.scope(), pilot_scope.as_deref())).is_some()
            }),
            pilot_scope,
            ..Self::default()
        }
    }

    pub fn connect(&mut self, ctx: &Context) {
        if self.worker.is_some() || self.busy || !self.enabled {
            return;
        }
        let (sender, receiver) = unbounded();
        let (results, result) = unbounded();
        let ctx = ctx.clone();
        let Some(api) = Client::configured() else {
            return;
        };
        let scope = credential_scope(api.scope(), self.pilot_scope.as_deref());
        let device_scope = format!("{scope} publishing device");
        self.device = credential::load(&device_scope).unwrap_or_else(|| {
            let id = format!("{:032x}", rand::random::<u128>());
            if credential::save(&device_scope, &id) {
                id
            } else {
                String::new()
            }
        });
        if std::thread::Builder::new()
            .name("String accounts".into())
            .spawn(move || {
                let mut worker = Worker {
                    api,
                    tokens: None,
                    scope,
                    persistent: true,
                    pending_mfa: None,
                    recovering: false,
                };
                for job in receiver {
                    if results.send(worker.run(job)).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            })
            .is_ok()
        {
            self.worker = Some(sender);
            self.result = Some(result);
            self.send(Action::Restore);
        }
    }

    pub fn send(&mut self, action: Action) {
        if !self.busy && self.worker.as_ref().is_some_and(|w| w.send(action).is_ok()) {
            self.busy = true;
            self.note.clear();
        }
    }

    pub fn picture(&mut self, owner: String, revision: String) {
        if self.busy || self.worker.is_none() {
            return;
        }
        self.image = None;
        self.image_for = owner.clone();
        self.image_revision.clone_from(&revision);
        self.send(Action::Picture(owner, revision));
    }

    pub fn matching_picture(&self, owner: &str, revision: &str) -> Option<&TextureHandle> {
        if self.image_for == owner && self.image_revision == revision {
            self.image.as_ref()
        } else {
            None
        }
    }

    pub fn find_profile(&mut self, handle: &str) {
        if !self.busy && !self.me.is_null() {
            self.requested_handle = handle.to_owned();
            self.other = Value::Null;
            self.last_lookup = None;
            self.rpc("find", json!({"handle":handle}));
        }
    }

    pub fn browse_profiles(&mut self, after: &str) {
        if !self.busy && !self.me.is_null() {
            self.directory_after = after.to_owned();
            self.directory_requested = true;
            self.rpc("directory", json!({"after":after.to_ascii_lowercase()}));
        }
    }

    pub fn rpc(&mut self, op: &'static str, args: Value) {
        self.send(Action::Rpc(op, args));
    }

    pub fn set_consent(&mut self, s: &mut Session, fields: Vec<String>, make_private: bool) {
        let id = self.me["id"].as_str().unwrap_or_default();
        let removed: Vec<_> = self.me["fields"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|name| !fields.iter().any(|field| field == name))
            .collect();
        if make_private || !removed.is_empty() {
            removal::remember(s, id, &removed, make_private);
            self.next_sync = Some(Instant::now() + Duration::from_secs(30));
        }
        let pending = removal::pending(s, id);
        if make_private || pending["private"] == true {
            self.rpc("visibility", json!({"public":false}));
        } else {
            let mut fields = fields;
            if let Some(removed) = pending["fields"].as_array() {
                fields.retain(|field| !removed.iter().any(|item| item.as_str() == Some(field)));
            }
            self.rpc("consent", json!({"fields":fields}));
        }
    }

    pub fn removal_pending(&self, s: &Session) -> bool {
        self.me["id"]
            .as_str()
            .is_some_and(|id| !removal::pending(s, id).is_null())
    }

    pub fn deletion_only(&self) -> bool {
        matches!(self.me["state"].as_str(), Some("deleting" | "restricted"))
    }

    pub fn select_device(&mut self, replace: bool) {
        if self.device.is_empty() {
            self.note = "Windows could not protect this PC’s publishing credential.".into();
            return;
        }
        self.rpc("publisher", json!({"device":self.device,"replace":replace}));
    }

    pub fn tick(&mut self, s: &mut Session, ctx: &Context) {
        if self
            .directory_at
            .is_some_and(|at| at.elapsed() >= Duration::from_secs(60))
        {
            self.directory.clear();
            self.directory_at = None;
            self.directory_requested = false;
        }
        if self
            .last_lookup
            .is_some_and(|at| at.elapsed() >= Duration::from_secs(60))
        {
            self.other = Value::Null;
            self.last_lookup = None;
            self.requested_handle.clear();
            if self.me["id"].as_str() != Some(self.image_for.as_str()) {
                self.image = None;
                self.image_revision.clear();
            }
        }
        if std::mem::take(&mut self.restore_on_start) {
            self.connect(ctx);
        }
        if let Some(result) = self.result.as_ref().and_then(|r| r.try_recv().ok()) {
            self.busy = false;
            match result {
                Ok(Feedback::Profile(data)) => {
                    let settings_changed =
                        self.me["generation"] != data["generation"] || self.me["id"] != data["id"];
                    let sharing_changed = settings_changed || self.me["fields"] != data["fields"];
                    if self.me["handle"] != data["handle"] || self.me["id"] != data["id"] {
                        self.handle = data["handle"].as_str().unwrap_or_default().into();
                    }
                    self.me = data;
                    let selected = self.me["fields"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|k| k.as_str().map(str::to_owned))
                        .collect::<Vec<_>>();
                    if sharing_changed {
                        self.preview = None;
                        self.selection = selected;
                    }
                    self.recovery = false;
                    self.authenticator = false;
                    if self.me["session_only"] == true {
                        self.note =
                            "Signed in for this session. Windows couldn’t save the credential."
                                .into();
                    }
                    removal::acknowledge(s, &self.me);
                    if settings_changed {
                        self.next_sync = None;
                    }
                }
                Ok(Feedback::Result(value)) => {
                    self.other = value;
                    self.last_lookup = Some(Instant::now());
                    ctx.request_repaint_after(Duration::from_secs(60));
                }
                Ok(Feedback::Directory(names)) => {
                    self.directory = names;
                    self.directory_at = Some(Instant::now());
                    ctx.request_repaint_after(Duration::from_secs(60));
                }
                Ok(Feedback::Picture(image)) => {
                    self.image = Some(ctx.load_texture(
                        "String profile",
                        image,
                        egui::TextureOptions::LINEAR,
                    ))
                }
                Ok(Feedback::LocalPicture(image)) => {
                    use base64::Engine as _;
                    s.set_field(
                        "localProfilePicture",
                        base64::engine::general_purpose::STANDARD
                            .encode(image)
                            .into(),
                    );
                    self.local_loaded = false;
                }
                Ok(Feedback::Recovery) => {
                    self.authenticator = false;
                    self.recovery = true;
                }
                Ok(Feedback::VerificationSent) => {
                    self.form = 3;
                    self.note = "If signup is available, enter the code sent to your email.".into();
                }
                Ok(Feedback::Authenticator) => {
                    self.code.clear();
                    self.authenticator = true;
                }
                Ok(Feedback::Note(note)) => self.note = note.into(),
                Ok(Feedback::Unchanged) => {}
                Ok(feedback @ (Feedback::SignedOut | Feedback::Deleted)) => {
                    if matches!(feedback, Feedback::Deleted)
                        && let Some(id) = self.me["id"].as_str()
                    {
                        removal::forget(s, id);
                    }
                    self.me = Value::Null;
                    self.other = Value::Null;
                    self.image = None;
                    self.image_revision.clear();
                    self.requested_handle.clear();
                    self.directory.clear();
                    self.directory_requested = false;
                    self.directory_at = None;
                    self.directory_after.clear();
                    self.image_for.clear();
                    self.handle.clear();
                    self.lookup.clear();
                    self.email.clear();
                    self.form = 0;
                    self.takeover = false;
                    self.private_confirm = false;
                    self.delete_confirm = false;
                    self.next_sync = None;
                    self.last_lookup = None;
                    self.password.clear();
                    self.code.clear();
                    self.selection.clear();
                    self.recovery = false;
                    self.authenticator = false;
                    self.preview = None;
                }
                Err(error) => self.note = error,
            }
        }
        if self.busy || self.me.is_null() || self.deletion_only() {
            return;
        }
        let now = Instant::now();
        if let Some(next) = self.next_sync.filter(|next| *next > now) {
            ctx.request_repaint_after(next - now);
            return;
        }
        let pending = removal::pending(s, self.me["id"].as_str().unwrap_or_default());
        if !pending.is_null() {
            if pending["private"] == true {
                self.rpc("visibility", json!({"public":false}));
            } else {
                self.rpc("revoke", json!({"fields":pending["fields"]}));
            }
            self.next_sync = Some(now + Duration::from_secs(300));
            ctx.request_repaint_after(Duration::from_secs(300));
            return;
        }
        if self.me["publisher"].as_str() != Some(self.device.as_str())
            || !self.me["fields"]
                .as_array()
                .is_some_and(|fields| !fields.is_empty())
            || self.me["public"] != true
        {
            return;
        }
        if let Some(sent) = self.me["published_at"].as_i64() {
            let remaining = sent
                .saturating_add(86_400)
                .saturating_sub(chrono::Utc::now().timestamp());
            if remaining > 0 {
                let delay = Duration::from_secs(remaining.min(86_400) as u64);
                self.next_sync = Some(now + delay);
                ctx.request_repaint_after(delay);
                return;
            }
        }
        let selected = self.me["fields"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|k| k.as_str().map(str::to_owned))
            .collect::<Vec<_>>();
        let source = summary::Source::capture(s, &selected);
        self.send(Action::Sync(
            Box::new(source),
            selected,
            self.me["summary"].clone(),
            self.me["generation"].clone(),
            self.device.clone(),
        ));
        let period = Duration::from_secs(900);
        self.next_sync = Some(now + period);
        ctx.request_repaint_after(period);
    }

    pub fn choose_local(&mut self, path: PathBuf, ctx: &Context) {
        if let Some(worker) = &self.worker {
            if !self.busy && worker.send(Action::LocalPicture(path)).is_ok() {
                self.busy = true;
            }
            return;
        }
        let (send, result) = unbounded();
        let ctx = ctx.clone();
        if std::thread::Builder::new()
            .name("String profile picture".into())
            .spawn(move || {
                let _ = send.send(prepare(&path).map(Feedback::LocalPicture));
                ctx.request_repaint();
            })
            .is_ok()
        {
            self.result = Some(result);
            self.busy = true;
        }
    }
}

fn credential_scope(origin: &str, pilot: Option<&str>) -> String {
    let Some(pilot) = pilot else {
        return origin.into();
    };
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hash = DefaultHasher::new();
    pilot.hash(&mut hash);
    format!("{origin} private pilot {:x}", hash.finish())
}

#[cfg(test)]
mod account_state_tests {
    use super::*;

    #[test]
    fn background_refresh_keeps_edits_and_sign_out_clears_account_actions() {
        let (send, result) = unbounded();
        let profile = json!({"id":"owner","state":"active","handle":"Current","generation":7,
            "public":true,"fields":["total"],"summary":{"total":14}});
        let mut account = Account {
            result: Some(result),
            me: profile.clone(),
            handle: "Unsaved".into(),
            selection: vec!["albums".into()],
            preview: Some(json!({"albums":[]})),
            private_confirm: true,
            delete_confirm: true,
            takeover: true,
            email: "fixture@example.invalid".into(),
            lookup: "LastSearch".into(),
            next_sync: Some(Instant::now() + Duration::from_secs(900)),
            ..Default::default()
        };
        let mut session = Session::new(Default::default(), Default::default(), Default::default());
        let ctx = Context::default();
        send.send(Ok(Feedback::Profile(profile))).unwrap();
        account.tick(&mut session, &ctx);
        assert_eq!(account.handle, "Unsaved");
        assert_eq!(account.selection, ["albums"]);
        assert!(account.preview.is_some());
        send.send(Ok(Feedback::SignedOut)).unwrap();
        account.tick(&mut session, &ctx);
        assert!(account.email.is_empty() && account.lookup.is_empty());
        assert!(!account.private_confirm && !account.delete_confirm && !account.takeover);
        assert!(account.next_sync.is_none() && account.preview.is_none());
    }
}
