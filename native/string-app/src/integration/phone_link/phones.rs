//! Paired phones and the pairing code. Only each token's SHA-256 is kept, in `<data>\phone-link.json`.
use base64::Engine;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fmt, fs, io,
    path::{Path, PathBuf},
};

const FILE: &str = "phone-link.json";
/// Letters and digits that can't be mistaken for each other (no I, L, O, 0 or 1).
pub(crate) const ALPHABET: &str = "ABCDEFGHJKMNPQRSTUVWXYZ23456789";
const CODE_LIFE: i64 = 10 * 60 * 1000;
const TRIES: u8 = 5;
const NAME_MAX: usize = 40;

pub struct PhoneInfo {
    pub id: String,
    pub name: String,
    pub paired: i64,
    pub seen: i64,
}

#[derive(Serialize, Deserialize, Clone)]
struct Saved {
    id: String,
    name: String,
    /// The token's SHA-256, lowercase hex.
    token: String,
    paired: i64,
    #[serde(default)]
    seen: i64,
}

#[derive(Serialize, Deserialize, Default)]
struct File {
    #[serde(default)]
    profile: String,
    phones: Vec<Saved>,
}

struct Code {
    /// Eight letters from `ALPHABET`, without the dash.
    text: String,
    expires: i64,
    wrong: u8,
}

#[derive(Debug)]
pub enum PairError {
    NoCode,
    Expired,
    Wrong,
    Voided,
    /// The phone-link file couldn't be written, so the pairing wouldn't last.
    NotSaved(String),
}
impl fmt::Display for PairError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NoCode => {
                "There's no pairing code right now. Press Pair a phone in String's Settings."
            }
            Self::Expired => {
                "That code has run out. Press Pair a phone in String's Settings for a new one."
            }
            Self::Wrong => "That isn't the code String shows.",
            Self::Voided => {
                "Too many wrong codes. Press Pair a phone in String's Settings for a new one."
            }
            Self::NotSaved(e) => return write!(f, "String couldn't save the pairing: {e}"),
        })
    }
}

pub struct Phones {
    path: PathBuf,
    pub(super) profile: String,
    readable: bool,
    phones: Vec<Saved>,
    code: Option<Code>,
}

fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).expect("the system's random numbers");
    bytes
}
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
fn hash(token: &str) -> String {
    hex(&Sha256::digest(token.as_bytes()))
}
/// Equal strings, compared without stopping at the first difference.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}
fn plain_code(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .flat_map(char::to_uppercase)
        .collect()
}
fn clean_name(name: &str) -> String {
    let name: String = name.chars().filter(|c| !c.is_control()).collect();
    let name: String = name.trim().chars().take(NAME_MAX).collect();
    if name.is_empty() {
        "Phone".into()
    } else {
        name
    }
}
fn write_atomic(path: &Path, text: &str) -> io::Result<()> {
    let tmp = path.with_extension("json.tmp");
    let written = fs::write(&tmp, text).and_then(|()| fs::rename(&tmp, path));
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    written
}

impl Phones {
    /// The paired phones in `data`. A file that can't be read gives none, and the problem to log.
    pub fn load(data: &Path) -> (Phones, Option<String>) {
        let path = data.join(FILE);
        let (file, problem) = match fs::read_to_string(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => (File::default(), None),
            Err(e) => (
                File::default(),
                Some(format!("{FILE} could not be read: {e}")),
            ),
            Ok(text) => match serde_json::from_str::<File>(&text) {
                Ok(file) => (file, None),
                Err(e) => (
                    File::default(),
                    Some(format!("{FILE} could not be read: {e}")),
                ),
            },
        };
        let migrate = file.profile.is_empty() && !file.phones.is_empty();
        let mut phones = Phones {
            path,
            readable: problem.is_none(),
            profile: if file.profile.is_empty() { hex(&random::<16>()) } else { file.profile },
            phones: file.phones,
            code: None,
        };
        if migrate && let Err(e) = phones.save() {
            // Old tokens still work. Advertise an identity only once it can survive a restart.
            phones.profile.clear();
            return (phones, Some(format!("Profile identity could not be saved: {e}")));
        }
        (phones, problem)
    }

    /// A new pairing code, `XXXX-XXXX`, good for ten minutes. It replaces any other.
    pub fn new_code(&mut self, now: i64) -> String {
        let letters = ALPHABET.as_bytes();
        let mut text = String::new();
        while text.len() < 8 {
            for b in random::<16>() {
                // 248 is the largest multiple of 31 under 256: no letter comes up more often than another.
                if b < 248 && text.len() < 8 {
                    text.push(letters[b as usize % letters.len()] as char);
                }
            }
        }
        self.code = Some(Code {
            text,
            expires: now + CODE_LIFE,
            wrong: 0,
        });
        self.code(now).expect("a code just made").0
    }
    #[cfg(test)]
    pub(crate) fn set_code(&mut self, text: &str, now: i64) {
        self.code = Some(Code {
            text: plain_code(text),
            expires: now + CODE_LIFE,
            wrong: 0,
        });
    }

    /// The live code as shown (`XXXX-XXXX`) and when it runs out.
    pub fn code(&self, now: i64) -> Option<(String, i64)> {
        let c = self.code.as_ref().filter(|c| now <= c.expires)?;
        Some((format!("{}-{}", &c.text[..4], &c.text[4..]), c.expires))
    }

    pub fn cancel_code(&mut self) {
        self.code = None;
    }

    /// Pairs a phone with the live code: its token (to give the phone, never kept) and its id.
    pub fn pair(
        &mut self,
        code: &str,
        name: &str,
        now: i64,
    ) -> Result<(String, String), PairError> {
        let live = self.code.as_mut().ok_or(PairError::NoCode)?;
        if now > live.expires {
            self.code = None;
            return Err(PairError::Expired);
        }
        if !same(&plain_code(code), &live.text) {
            live.wrong += 1;
            if live.wrong >= TRIES {
                self.code = None;
                return Err(PairError::Voided);
            }
            return Err(PairError::Wrong);
        }
        self.code = None;
        if self.profile.is_empty() { self.profile = hex(&random::<16>()); }
        let token = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(random::<32>());
        let id = format!("p-{}", hex(&random::<4>()));
        self.phones.push(Saved {
            id: id.clone(),
            name: clean_name(name),
            token: hash(&token),
            paired: now,
            seen: 0,
        });
        // A phone whose pairing wasn't saved would be refused after String restarts: say so now instead.
        if let Err(e) = self.save() {
            self.phones.pop();
            return Err(PairError::NotSaved(e.to_string()));
        }
        Ok((token, id))
    }

    /// The phone a token belongs to, noting that it was seen now.
    pub fn authorize(&mut self, token: &str, now: i64) -> Option<String> {
        let hashed = hash(token);
        let mut found = None;
        for p in &mut self.phones {
            if same(&p.token, &hashed) {
                p.seen = now;
                found = Some(p.id.clone());
            }
        }
        found
    }

    pub(super) fn root(&self) -> &Path {
        self.path.parent().expect("pairing file has a data folder")
    }

    pub(super) fn contains(&self, id: &str) -> bool {
        self.phones.iter().any(|phone| phone.id == id)
    }

    pub fn list(&self) -> Vec<PhoneInfo> {
        self.phones
            .iter()
            .map(|p| PhoneInfo {
                id: p.id.clone(),
                name: p.name.clone(),
                paired: p.paired,
                seen: p.seen,
            })
            .collect()
    }

    /// Forgets a phone: its token stops working at once.
    pub fn remove(&mut self, id: &str) -> io::Result<()> {
        let Some(index) = self.phones.iter().position(|p| p.id == id) else { return Ok(()) };
        let removed = self.phones.remove(index);
        if let Err(error) = self.save() {
            self.phones.insert(index, removed);
            return Err(error);
        }
        Ok(())
    }

    pub fn save(&self) -> io::Result<()> {
        if !self.readable {
            return Err(io::Error::other("The existing pairing file could not be read."));
        }
        let text = serde_json::to_string_pretty(&File {
            profile: self.profile.clone(),
            phones: self.phones.clone(),
        })
        .expect("plain JSON values");
        write_atomic(&self.path, &text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    use tempfile::tempdir;

    const NOW: i64 = 1_764_806_400_000;

    fn with_code(dir: &std::path::Path, code: &str) -> Phones {
        let (mut phones, problem) = Phones::load(dir);
        assert!(problem.is_none());
        phones.set_code(code, NOW);
        phones
    }

    #[test]
    fn code_pairs_once() {
        let dir = tempdir().unwrap();
        let mut phones = with_code(dir.path(), "K7QM3XDP");
        assert!(phones.pair("K7QM-3XDP", "iPhone", NOW + 1).is_ok());
        assert!(matches!(
            phones.pair("K7QM-3XDP", "iPhone", NOW + 2),
            Err(PairError::NoCode)
        ));
    }

    #[test]
    fn new_code_reads_as_two_groups_of_four() {
        let dir = tempdir().unwrap();
        let (mut phones, _) = Phones::load(dir.path());
        let code = phones.new_code(NOW);
        assert_eq!(code.len(), 9);
        assert_eq!(&code[4..5], "-");
        assert!(code.replace('-', "").chars().all(|c| ALPHABET.contains(c)));
        assert_eq!(
            phones.code(NOW).map(|(c, at)| (c, at)),
            Some((code, NOW + 600_000))
        );
    }

    #[test]
    fn code_ignores_case_spaces_and_dash() {
        let dir = tempdir().unwrap();
        let mut phones = with_code(dir.path(), "K7QM3XDP");
        assert!(phones.pair(" k7qm 3xdp ", "iPhone", NOW + 1).is_ok());
    }

    #[test]
    fn code_expires_after_ten_minutes() {
        let dir = tempdir().unwrap();
        let mut phones = with_code(dir.path(), "K7QM3XDP");
        assert!(phones.pair("K7QM3XDP", "iPhone", NOW + 599_000).is_ok());
        let mut phones = with_code(dir.path(), "K7QM3XDP");
        assert!(matches!(
            phones.pair("K7QM3XDP", "iPhone", NOW + 600_001),
            Err(PairError::Expired)
        ));
    }

    #[test]
    fn five_wrong_tries_void_the_code() {
        let dir = tempdir().unwrap();
        let mut phones = with_code(dir.path(), "K7QM3XDP");
        for _ in 0..4 {
            assert!(matches!(
                phones.pair("AAAA-AAAA", "x", NOW + 1),
                Err(PairError::Wrong)
            ));
        }
        assert!(matches!(
            phones.pair("AAAA-AAAA", "x", NOW + 1),
            Err(PairError::Voided)
        ));
        assert!(matches!(
            phones.pair("K7QM3XDP", "x", NOW + 1),
            Err(PairError::NoCode)
        ));
    }

    #[test]
    fn file_keeps_only_token_hashes() {
        let dir = tempdir().unwrap();
        let mut phones = with_code(dir.path(), "K7QM3XDP");
        let (token, id) = phones.pair("K7QM3XDP", "iPhone", NOW + 1).unwrap();
        let text = std::fs::read_to_string(dir.path().join("phone-link.json")).unwrap();
        let hash: String = Sha256::digest(token.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert!(!text.contains(&token));
        assert!(text.contains(&hash));
        assert!(text.contains(&id));
        assert_eq!(token.len(), 43, "32 bytes as base64url without padding");
    }

    #[test]
    fn removed_phone_is_refused() {
        let dir = tempdir().unwrap();
        let mut phones = with_code(dir.path(), "K7QM3XDP");
        let (token, id) = phones.pair("K7QM3XDP", "iPhone", NOW + 1).unwrap();
        assert_eq!(phones.authorize(&token, NOW + 2), Some(id.clone()));
        assert_eq!(phones.authorize("made-up", NOW + 2), None);
        phones.remove(&id).unwrap();
        assert_eq!(phones.authorize(&token, NOW + 3), None);
        let (mut again, _) = Phones::load(dir.path());
        assert_eq!(again.authorize(&token, NOW + 4), None);
        assert!(again.list().is_empty());
    }

    #[test]
    fn names_are_cleaned_and_seen_is_saved() {
        let dir = tempdir().unwrap();
        let mut phones = with_code(dir.path(), "K7QM3XDP");
        let long = format!("  My\u{7}Phone{}  ", "x".repeat(60));
        let (token, _) = phones.pair("K7QM3XDP", &long, NOW + 1).unwrap();
        phones.authorize(&token, NOW + 50);
        phones.save().unwrap();
        let (again, _) = Phones::load(dir.path());
        let list = again.list();
        assert_eq!(list.len(), 1);
        assert!(list[0].name.starts_with("MyPhonexx"));
        assert_eq!(list[0].name.chars().count(), 40);
        assert_eq!((list[0].paired, list[0].seen), (NOW + 1, NOW + 50));
        let mut phones = with_code(dir.path(), "K7QM3XDP");
        phones.pair("K7QM3XDP", " \t ", NOW + 1).unwrap();
        assert!(phones.list().iter().any(|p| p.name == "Phone"));
    }

    #[test]
    fn broken_file_reads_as_no_phones() {
        let dir = tempdir().unwrap();
        std::fs::write(dir.path().join("phone-link.json"), "{\"phones\": [").unwrap();
        let (phones, problem) = Phones::load(dir.path());
        assert!(phones.list().is_empty());
        assert!(problem.is_some());
        assert!(phones.save().is_err());
        assert_eq!(std::fs::read_to_string(dir.path().join(FILE)).unwrap(), "{\"phones\": [");
    }
}
