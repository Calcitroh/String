//! Your own cover server: a place on the web you run (`tools\cover-server` in String's source) that keeps your songs'
//! own covers, so Discord can show them. Its address and upload key are in `cover-server.json` in the data folder,
//! never in state.json (which goes into the daily backups). Pictures go up once, named by their SHA-256; the names
//! already there are remembered in `own-covers.json`, per address.

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fmt::{self, Write as _},
    fs, io,
    path::Path,
    time::Duration,
};

const FILE: &str = "cover-server.json";
const MEMORY: &str = "own-covers.json";
/// Names remembered per address, newest kept.
const KEPT: usize = 5000;

#[derive(Clone, PartialEq, Eq)]
pub struct CoverServer {
    pub address: String,
    pub key: String,
}

impl fmt::Debug for CoverServer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CoverServer")
            .field("address", &self.address)
            .field("key", &"…")
            .finish()
    }
}

/// An address String may send covers to: https, or plain http to this PC only (tests). Each picture's address is this
/// one plus its name, and Discord shows it to everyone, so it may hold no name or password and no `?` or `#` part (a
/// token there would be published with every cover).
pub fn allowed(address: &str) -> bool {
    let Ok(url) = url::Url::parse(address.trim()) else {
        return false;
    };
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return false;
    }
    match url.scheme() {
        "https" => url.host().is_some(),
        "http" => matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]")),
        _ => false,
    }
}

/// The server set in the data folder, if it is a usable one.
pub fn load(data: &Path) -> Option<CoverServer> {
    let text = fs::read_to_string(data.join(FILE)).ok()?;
    let json: Value = serde_json::from_str(&text).ok()?;
    let address = json["address"]
        .as_str()?
        .trim()
        .trim_end_matches('/')
        .to_string();
    let key = json["key"].as_str()?.trim().to_string();
    (allowed(&address) && !key.is_empty()).then_some(CoverServer { address, key })
}

/// Keep the server (`None` takes it away).
pub fn save(data: &Path, server: Option<&CoverServer>) -> io::Result<()> {
    let path = data.join(FILE);
    match server {
        None => match fs::remove_file(&path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            other => other,
        },
        Some(s) => write_atomic(
            data,
            FILE,
            &serde_json::to_string_pretty(&json!({ "address": s.address, "key": s.key }))?,
        ),
    }
}

/// A picture's name on the server: its SHA-256 in lower-case hex, and ".jpg".
pub fn picture_name(jpeg: &[u8]) -> String {
    let mut out = String::with_capacity(68);
    for b in Sha256::digest(jpeg) {
        let _ = write!(out, "{b:02x}");
    }
    out.push_str(".jpg");
    out
}

pub fn address_of(server: &CoverServer, name: &str) -> String {
    format!("{}/{name}", server.address.trim_end_matches('/'))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Upload {
    /// On the server (sent now, or already there): its address.
    Stored(String),
    /// The server said no (a wrong key): the status it answered.
    Refused(u16),
    /// Couldn't be sent (offline, the server down or confused).
    Failed(String),
}

/// Send one JPEG.
pub fn upload(server: &CoverServer, jpeg: &[u8]) -> Upload {
    let name = picture_name(jpeg);
    let address = address_of(server, &name);
    let agent = concat!("String/", env!("CARGO_PKG_VERSION"));
    let answer = string_http::HTTP.put(&address, Duration::from_secs(15), jpeg, |r| {
        r.header("Authorization", format!("Bearer {}", server.key))
            .header("Content-Type", "image/jpeg")
            .header("User-Agent", agent)
    });
    match answer {
        Ok(r) if matches!(r.status().as_u16(), 200 | 201) => Upload::Stored(address),
        Ok(r) => Upload::Failed(format!("the server answered {}", r.status().as_u16())),
        Err(ureq::Error::StatusCode(code @ (401 | 403))) => Upload::Refused(code),
        Err(e) => Upload::Failed(e.to_string()),
    }
}

/// The pictures already on each server.
#[derive(Default)]
pub struct Uploaded {
    by_address: HashMap<String, (VecDeque<String>, HashSet<String>)>,
}

impl Uploaded {
    pub fn load(data: &Path) -> Uploaded {
        let mut out = Uploaded::default();
        let json = fs::read_to_string(data.join(MEMORY))
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok());
        for (address, names) in json
            .as_ref()
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            for name in names
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                out.insert(address, name);
            }
        }
        out
    }

    pub fn contains(&self, address: &str, name: &str) -> bool {
        self.by_address
            .get(address)
            .is_some_and(|(_, set)| set.contains(name))
    }

    pub fn insert(&mut self, address: &str, name: &str) {
        let (order, set) = self.by_address.entry(address.to_string()).or_default();
        if set.insert(name.to_string()) {
            order.push_back(name.to_string());
            while order.len() > KEPT {
                if let Some(old) = order.pop_front() {
                    set.remove(&old);
                }
            }
        }
    }

    pub fn save(&self, data: &Path) -> io::Result<()> {
        let mut map = Map::new();
        let mut addresses: Vec<_> = self.by_address.keys().collect();
        addresses.sort();
        for address in addresses {
            let names = self.by_address[address].0.iter().cloned().map(Value::from);
            map.insert(address.clone(), Value::Array(names.collect()));
        }
        write_atomic(data, MEMORY, &Value::Object(map).to_string())
    }
}

/// A copy left behind by a failed write would keep the upload key on disk after it was replaced or removed, so the
/// temporary file has one fixed name (the next save takes it over) and goes when a write fails. Its text reaches the
/// disk before it takes the old file's place, so a power cut can't leave an empty file.
fn write_atomic(data: &Path, name: &str, text: &str) -> io::Result<()> {
    let tmp = data.join(format!("{name}.tmp"));
    let written = write_synced(&tmp, text).and_then(|()| fs::rename(&tmp, data.join(name)));
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    written
}

fn write_synced(path: &Path, text: &str) -> io::Result<()> {
    let mut file = fs::File::create(path)?;
    io::Write::write_all(&mut file, text.as_bytes())?;
    file.sync_all()
}
