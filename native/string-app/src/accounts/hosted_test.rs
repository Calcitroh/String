use super::*;
use chrono::Local;
use serde::Deserialize;
use std::{io, thread};
use string_core::stats::Track;

#[derive(Deserialize)]
struct Fixture {
    run: String,
    accounts: Vec<Identity>,
}

#[derive(Deserialize)]
struct Identity {
    id: String,
    email: String,
    password: String,
    role: String,
}

struct Desktop {
    account: Account,
    session: Session,
    ctx: Context,
    root: tempfile::TempDir,
    scope: String,
}

impl Desktop {
    fn new() -> io::Result<Self> {
        let root = tempfile::tempdir()?;
        let api = Client::configured().expect("provide the pilot project URL and publishable key");
        assert!(api.scope().starts_with("https://"));
        let account = Account::new(root.path(), false, true);
        let scope = credential_scope(api.scope(), root.path().to_str());
        let mut desktop = Self {
            account,
            session: Session::new(Default::default(), Default::default(), Default::default()),
            ctx: Context::default(),
            root,
            scope,
        };
        desktop.account.connect(&desktop.ctx);
        desktop.wait();
        Ok(desktop)
    }

    fn wait(&mut self) {
        let until = Instant::now() + Duration::from_secs(25);
        loop {
            self.account.tick(&mut self.session, &self.ctx);
            if !self.account.busy {
                break;
            }
            assert!(Instant::now() < until, "account worker timed out");
            thread::sleep(Duration::from_millis(20));
        }
    }

    fn send(&mut self, action: Action) {
        self.account.send(action);
        assert!(self.account.busy, "account worker failed to queue request");
        self.wait();
    }

    fn rpc(&mut self, op: &'static str, args: Value) {
        self.send(Action::Rpc(op, args));
        assert!(self.account.note.is_empty(), "{op}: {}", self.account.note);
    }

    fn sign_in(&mut self, identity: &Identity) {
        self.send(Action::SignIn(identity.email.clone(), identity.password.clone()));
        assert_eq!(self.account.me["id"], identity.id, "disposable identity");
        assert_eq!(self.account.me["public"], false);
        assert_eq!(self.account.me["fields"], json!([]));
    }

    fn restore(&mut self, identity: &Identity) {
        self.account = Account::new(self.root.path(), false, true);
        self.account.tick(&mut self.session, &self.ctx);
        self.wait();
        assert_eq!(self.account.me["id"], identity.id, "restored Windows credential");
    }
}

impl Drop for Desktop {
    fn drop(&mut self) {
        credential::clear(&self.scope);
        credential::clear(&format!("{} publishing device", self.scope));
    }
}

#[test]
#[ignore = "requires explicit disposable accounts on an invite-only hosted pilot"]
fn hosted_desktop_accounts_share_and_remove_an_aggregate() -> Result<(), Box<dyn std::error::Error>> {
    let fixture: Fixture = serde_json::from_slice(&std::fs::read(std::env::var_os(
        "STRING_PROFILE_QA_INPUT",
    ).expect("provide the disposable pilot fixture"))?)?;
    assert_eq!(fixture.run.len(), 12);
    assert!(fixture.run.bytes().all(|b| b.is_ascii_hexdigit()));
    for member in &fixture.accounts {
        assert_eq!(member.email, format!("string-qa-{}-{}@example.invalid", fixture.run, member.role));
    }
    let identity = |role: &str| fixture.accounts.iter().find(|member| member.role == role).unwrap();
    let mut owner = Desktop::new()?;
    let mut viewer = Desktop::new()?;
    owner.sign_in(identity("owner"));
    viewer.sign_in(identity("viewer"));
    viewer.restore(identity("viewer"));

    let handle = format!("Pilot{}", fixture.run);
    owner.rpc("handle", json!({"handle":handle}));
    viewer.send(Action::Rpc("find", json!({"handle":handle})));
    assert_eq!(viewer.account.note, "Profile or picture unavailable.");
    assert!(viewer.account.other.is_null());

    owner.session.listening.add(
        &Track("fixture".into(), "Generated track".into(), "Generated artist".into()),
        840.,
        Local::now().naive_local(),
    );
    owner.rpc("visibility", json!({"public":true}));
    owner.account.set_consent(&mut owner.session, vec!["total".into()], false);
    owner.wait();
    owner.account.select_device(true);
    owner.wait();
    assert_eq!(owner.account.me["summary"], json!({"total":14}));
    viewer.rpc("find", json!({"handle":handle}));
    assert_eq!(viewer.account.other["summary"], json!({"total":14}));
    assert!(viewer.account.other.get("publisher").is_none());

    owner.account.set_consent(&mut owner.session, Vec::new(), false);
    owner.wait();
    viewer.rpc("find", json!({"handle":handle}));
    assert_eq!(viewer.account.other["summary"], json!({}));
    owner.account.set_consent(&mut owner.session, Vec::new(), true);
    owner.wait();
    assert!(owner.session.field("profileRemoval").is_null());
    viewer.send(Action::Rpc("find", json!({"handle":handle})));
    assert_eq!(viewer.account.note, "Profile or picture unavailable.");
    owner.send(Action::SignOut);
    viewer.send(Action::SignOut);
    Ok(())
}
