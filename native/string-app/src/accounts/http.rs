use serde::Deserialize;
use serde_json::{Value, json};
use std::{io::Read, time::Duration};
use ureq::{
    Agent,
    tls::{RootCerts, TlsConfig},
};
use url::Url;

pub(super) struct Client {
    origin: Url,
    key: &'static str,
    agent: Agent,
}

#[derive(Deserialize)]
pub(super) struct Tokens {
    pub access_token: String,
    pub refresh_token: String,
    expires_in: u64,
    #[serde(default)]
    pub user: Value,
}
impl Tokens {
    pub fn expiry(&self) -> Duration {
        Duration::from_secs(self.expires_in.saturating_sub(45).max(10))
    }
}

impl Client {
    pub fn configured() -> Option<Self> {
        let origin = Url::parse(option_env!("STRING_SUPABASE_URL")?).ok()?;
        let key = option_env!("STRING_SUPABASE_KEY")?;
        let local = cfg!(debug_assertions)
            && origin.scheme() == "http"
            && origin.host_str() == Some("127.0.0.1");
        let hosted = origin.scheme() == "https"
            && origin
                .host_str()
                .is_some_and(|h| h.ends_with(".supabase.co"))
            && origin.port().is_none();
        if !(local || hosted)
            || !origin.username().is_empty()
            || origin.password().is_some()
            || origin.path() != "/"
            || origin.query().is_some()
            || origin.fragment().is_some()
            || (!local && !key.starts_with("sb_publishable_"))
        {
            return None;
        }
        let agent = Agent::config_builder()
            .tls_config(
                TlsConfig::builder()
                    .root_certs(RootCerts::PlatformVerifier)
                    .build(),
            )
            .max_redirects(0)
            .timeout_global(Some(Duration::from_secs(12)))
            .http_status_as_error(false)
            .build()
            .into();
        Some(Self { origin, key, agent })
    }

    pub fn scope(&self) -> &str {
        self.origin.as_str()
    }

    fn request(
        &self,
        method: &str,
        route: &str,
        access: Option<&str>,
        kind: &str,
        body: &[u8],
    ) -> Result<Vec<u8>, String> {
        let endpoint = self
            .origin
            .join(route)
            .map_err(|_| "Profile endpoint unavailable.")?;
        if endpoint.origin() != self.origin.origin() {
            return Err("Profile endpoint unavailable.".into());
        }
        let request = ureq::http::Request::builder()
            .method(method)
            .uri(endpoint.as_str())
            .header("apikey", self.key)
            .header("Content-Type", kind);
        let request = match access {
            Some(token) => request.header("Authorization", format!("Bearer {token}")),
            None => request,
        };
        let request = request.body(body).map_err(|_| "Invalid account request.")?;
        let mut response = self
            .agent
            .run(request)
            .map_err(|_| "Could not reach String accounts. Try again.")?;
        let status = response.status().as_u16();
        let mut bytes = Vec::new();
        const LIMIT: u64 = 65536;
        response
            .body_mut()
            .as_reader()
            .take(LIMIT + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| "Incomplete account response.")?;
        if bytes.len() as u64 > LIMIT {
            return Err("Account response is too large.".into());
        }
        if (200..300).contains(&status) {
            return Ok(bytes);
        }
        let message = match status {
            400 | 422 => "Check the values you entered.",
            401 => "Sign in again.",
            403 => "This action requires a verified account or fresh sign-in.",
            404 => "Profile or picture unavailable.",
            409 => "Profile changed. Refresh and try again.",
            429 => "Too many requests. Try again later.",
            _ => "String accounts are temporarily unavailable.",
        };
        Err(message.into())
    }

    pub fn json(
        &self,
        method: &str,
        route: &str,
        access: Option<&str>,
        value: Value,
    ) -> Result<Value, String> {
        let data = self.request(
            method,
            route,
            access,
            "application/json",
            &value.to_string().into_bytes(),
        )?;
        if data.is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_slice(&data).map_err(|_| "Invalid account response.".into())
    }

    pub fn auth(&self, path: &str, body: Value) -> Result<Tokens, String> {
        serde_json::from_value(self.json("POST", path, None, body)?)
            .map_err(|_| "Sign-in was not confirmed.".into())
    }

    pub fn profile(&self, token: &str, op: &str, args: Value) -> Result<Value, String> {
        let result = self.json(
            "POST",
            "/rest/v1/rpc/string_profile",
            Some(token),
            json!({"op":op,"args":args}),
        )?;
        if let Some(message) = result["error"].as_str() {
            return Err(message.chars().take(180).collect());
        }
        Ok(result)
    }

    pub fn upload(&self, token: &str, jpeg: &[u8]) -> Result<(), String> {
        self.request(
            "POST",
            "/functions/v1/profile-media?op=avatar",
            Some(token),
            "image/jpeg",
            jpeg,
        )?;
        Ok(())
    }

    pub fn avatar(&self, token: &str, owner: &str, id: &str) -> Result<Vec<u8>, String> {
        if [owner, id]
            .iter()
            .any(|s| s.len() != 36 || !s.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-'))
        {
            return Err("Picture unavailable.".into());
        }
        self.request(
            "GET",
            &format!("/functions/v1/profile-media?op=image&owner={owner}&revision={id}"),
            Some(token),
            "image/jpeg",
            &[],
        )
    }
}
