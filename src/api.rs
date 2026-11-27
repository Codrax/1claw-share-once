// Small blocking client for the bits of the 1Claw API share-once needs:
// vaults, writing/deleting a secret, share links and the audit log.
// Opening a share doesn't need an account at all, see open_share().
#![allow(dead_code)]

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

pub const DEFAULT_BASE_URL: &str = "https://api.1claw.co";

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum KeyKind {
    User,
    Agent,
}

#[derive(Clone, Debug)]
pub struct Credentials {
    pub base_url: String,
    pub kind: KeyKind,
    pub api_key: String,
}

#[derive(Deserialize, Debug, Clone)]
struct TokenResponse {
    access_token: String,
    expires_in: Option<u64>,
}

#[derive(Deserialize, Debug, Clone)]
pub struct Vault {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Deserialize, Debug, Clone)]
pub struct SecretMeta {
    pub id: String,
    pub path: String,
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub version: i64,
    #[serde(default)]
    pub expires_at: Option<String>,
}

#[derive(Deserialize, Debug, Clone, Default)]
pub struct Share {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub share_url: String,
    #[serde(default)]
    pub recipient_type: String,
    #[serde(default)]
    pub recipient_email: Option<String>,
    #[serde(default)]
    pub expires_at: Option<String>,
    #[serde(default)]
    pub max_access_count: Option<i64>,
}

/// one row of GET /v1/shares/outbound
#[derive(Deserialize, Debug, Clone, Default)]
pub struct ShareItem {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub secret_path: String,
    #[serde(default)]
    pub recipient_type: String,
    #[serde(default)]
    pub recipient_email: Option<String>,
    #[serde(default)]
    pub access_count: i64,
    #[serde(default)]
    pub max_access_count: Option<i64>,
    #[serde(default)]
    pub expires_at: Option<String>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub is_expired: bool,
}

#[derive(Deserialize, Debug, Clone)]
pub struct Opened {
    #[serde(default)]
    pub path: String,
    #[serde(rename = "type", default)]
    pub kind: String,
    pub value: String,
    #[serde(default)]
    pub access_count: i64,
    #[serde(default)]
    pub max_access_count: Option<i64>,
}

#[derive(Deserialize, Debug, Clone)]
pub struct AuditEvent {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub action: String,
    #[serde(default)]
    pub actor_id: String,
    #[serde(default)]
    pub actor_type: String,
    #[serde(default)]
    pub resource_id: String,
    #[serde(default)]
    pub details: Option<Value>,
    #[serde(default)]
    pub ip_address: Option<String>,
    #[serde(default)]
    pub created_at: String,
}

pub struct NewShare<'a> {
    pub email: Option<&'a str>,
    pub reads: i64,
    pub expires_at: &'a str,
    pub passphrase: Option<&'a str>,
    pub ip_allowlist: Vec<String>,
}

pub struct Client {
    http: reqwest::blocking::Client,
    creds: Credentials,
    token: Option<(String, Instant)>,
}

fn http() -> reqwest::blocking::Client {
    reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(20))
        .user_agent(concat!("share-once/", env!("CARGO_PKG_VERSION")))
        .build()
        .expect("http client")
}

impl Client {
    pub fn new(creds: Credentials) -> Self {
        Self { http: http(), creds, token: None }
    }

    pub fn base_url(&self) -> &str {
        &self.creds.base_url
    }

    fn url(&self, path: &str) -> String {
        format!("{}{}", self.creds.base_url.trim_end_matches('/'), path)
    }

    pub fn login(&mut self) -> Result<(), String> {
        let endpoint = match self.creds.kind {
            KeyKind::User => "/v1/auth/api-key-token",
            KeyKind::Agent => "/v1/auth/agent-token",
        };
        let resp = self
            .http
            .post(self.url(endpoint))
            .json(&json!({ "api_key": self.creds.api_key }))
            .send()
            .map_err(|e| format!("network error: {e}"))?;
        let tok: TokenResponse = read_json(resp)?;
        let ttl = tok.expires_in.unwrap_or(900).saturating_sub(30).max(30);
        self.token = Some((tok.access_token, Instant::now() + Duration::from_secs(ttl)));
        Ok(())
    }

    fn bearer(&mut self) -> Result<String, String> {
        match &self.token {
            Some((t, exp)) if Instant::now() < *exp => Ok(t.clone()),
            _ => {
                self.login()?;
                Ok(self.token.as_ref().unwrap().0.clone())
            }
        }
    }

    fn send(&mut self, method: reqwest::Method, path: &str, body: Option<&Value>) -> Result<reqwest::blocking::Response, String> {
        for attempt in 0..2 {
            let token = self.bearer()?;
            let mut req = self.http.request(method.clone(), self.url(path)).bearer_auth(token);
            if let Some(b) = body {
                req = req.json(b);
            }
            let resp = req.send().map_err(|e| format!("network error: {e}"))?;
            if resp.status() == reqwest::StatusCode::UNAUTHORIZED && attempt == 0 {
                self.token = None;
                continue;
            }
            return Ok(resp);
        }
        unreachable!()
    }

    fn get<T: for<'de> Deserialize<'de>>(&mut self, path: &str) -> Result<T, String> {
        let r = self.send(reqwest::Method::GET, path, None)?;
        read_json(r)
    }

    pub fn vaults(&mut self) -> Result<Vec<Vault>, String> {
        #[derive(Deserialize)]
        struct R {
            #[serde(default)]
            vaults: Vec<Vault>,
        }
        Ok(self.get::<R>("/v1/vaults")?.vaults)
    }

    pub fn put_secret(&mut self, vault_id: &str, path: &str, value: &str, expires_at: &str, label: &str) -> Result<SecretMeta, String> {
        let body = json!({
            "type": "generic",
            "value": value,
            "expires_at": expires_at,
            "metadata": { "created_by": "share-once", "label": label },
        });
        let r = self.send(reqwest::Method::PUT, &format!("/v1/vaults/{}/secrets/{}", enc(vault_id), enc_path(path)), Some(&body))?;
        read_json(r)
    }

    pub fn delete_secret(&mut self, vault_id: &str, path: &str) -> Result<(), String> {
        let r = self.send(reqwest::Method::DELETE, &format!("/v1/vaults/{}/secrets/{}", enc(vault_id), enc_path(path)), None)?;
        // already gone is fine, that's what we wanted
        if r.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(());
        }
        check(r).map(|_| ())
    }

    pub fn create_share(&mut self, secret_id: &str, s: &NewShare) -> Result<Share, String> {
        let mut body = json!({
            "recipient_type": if s.email.is_some() { "external_email" } else { "anyone_with_link" },
            "max_access_count": s.reads,
            "expires_at": s.expires_at,
            "permissions": ["read"],
        });
        if let Some(e) = s.email {
            body["email"] = Value::String(e.to_string());
        }
        if let Some(p) = s.passphrase.filter(|p| !p.is_empty()) {
            body["passphrase"] = Value::String(p.to_string());
        }
        if !s.ip_allowlist.is_empty() {
            body["ip_allowlist"] = json!(s.ip_allowlist);
        }
        let r = self.send(reqwest::Method::POST, &format!("/v1/secrets/{}/share", enc(secret_id)), Some(&body))?;
        read_json(r)
    }

    pub fn outbound(&mut self) -> Result<Vec<ShareItem>, String> {
        #[derive(Deserialize)]
        struct R {
            #[serde(default)]
            shares: Vec<ShareItem>,
        }
        Ok(self.get::<R>("/v1/shares/outbound")?.shares)
    }

    pub fn revoke(&mut self, share_id: &str) -> Result<(), String> {
        let r = self.send(reqwest::Method::DELETE, &format!("/v1/share/{}", enc(share_id)), None)?;
        if r.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(());
        }
        check(r).map(|_| ())
    }

    pub fn audit(&mut self, resource_id: &str) -> Result<Vec<AuditEvent>, String> {
        #[derive(Deserialize)]
        struct R {
            #[serde(default)]
            events: Vec<AuditEvent>,
        }
        Ok(self.get::<R>(&format!("/v1/audit/events?resource_id={}&limit=50", enc(resource_id)))?.events)
    }
}

#[derive(Debug, PartialEq, Clone)]
pub enum OpenError {
    /// used up, expired, revoked or never existed - the API doesn't say which
    Gone,
    NeedsPassphrase,
    Locked,
    Other(String),
}

/// Open a share link. No account needed, that's the point.
/// Every successful call uses up one of the share's reads.
pub fn open_share(base_url: &str, share_id: &str, passphrase: Option<&str>) -> Result<Opened, OpenError> {
    let url = format!("{}/v1/share/{}", base_url.trim_end_matches('/'), enc(share_id));
    let c = http();
    let req = match passphrase.filter(|p| !p.is_empty()) {
        Some(p) => c.post(&url).json(&json!({ "passphrase": p })),
        None => c.get(&url),
    };
    let r = req.send().map_err(|e| OpenError::Other(format!("network error: {e}")))?;
    match r.status().as_u16() {
        200 => r.json::<Opened>().map_err(|e| OpenError::Other(format!("bad response: {e}"))),
        404 | 410 => Err(OpenError::Gone),
        429 => Err(OpenError::Locked),
        401 | 403 if passphrase.is_none() => Err(OpenError::NeedsPassphrase),
        _ => Err(OpenError::Other(check(r).err().unwrap_or_default())),
    }
}

fn enc(s: &str) -> String {
    urlencoding::encode(s).into_owned()
}

fn enc_path(p: &str) -> String {
    p.split('/').map(enc).collect::<Vec<_>>().join("/")
}

fn check(resp: reqwest::blocking::Response) -> Result<reqwest::blocking::Response, String> {
    let status = resp.status();
    if status.is_success() {
        return Ok(resp);
    }
    let text = resp.text().unwrap_or_default();
    let msg = serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|v| {
            ["detail", "title", "error", "message"]
                .iter()
                .find_map(|k| v.get(*k).and_then(|m| m.as_str().map(str::to_string)))
        })
        .unwrap_or_else(|| text.chars().take(200).collect());
    Err(format!("{} {}", status.as_u16(), msg).trim().to_string())
}

fn read_json<T: for<'de> Deserialize<'de>>(resp: reqwest::blocking::Response) -> Result<T, String> {
    check(resp)?.json::<T>().map_err(|e| format!("bad response: {e}"))
}
