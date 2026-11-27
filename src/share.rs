// The local side of a share: what we remember about links we sent.
// No secret values are ever written here, just ids, labels and times.

use crate::api::{Client, NewShare, ShareItem};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Record {
    pub share_id: String,
    pub url: String,
    pub label: String,
    pub to: String,
    pub vault_id: String,
    pub secret_id: String,
    pub path: String,
    pub reads: i64,
    pub opened: i64,
    pub created_at: String,
    pub expires_at: String,
    pub passphrase: bool,
    /// delete the secret from the vault once the link is used up / expired
    pub cleanup: bool,
    pub cleaned: bool,
    pub revoked: bool,
    /// server stopped listing it
    pub gone: bool,
    pub first_read: Option<String>,
    pub last_ip: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    Waiting,
    Opened,
    UsedUp,
    Expired,
    Revoked,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Status::Waiting => "waiting",
            Status::Opened => "opened",
            Status::UsedUp => "burned",
            Status::Expired => "expired",
            Status::Revoked => "revoked",
        }
    }

    pub fn done(self) -> bool {
        matches!(self, Status::UsedUp | Status::Expired | Status::Revoked)
    }
}

impl Record {
    pub fn status(&self, now: chrono::DateTime<chrono::Utc>) -> Status {
        if self.revoked {
            return Status::Revoked;
        }
        if self.reads > 0 && self.opened >= self.reads {
            return Status::UsedUp;
        }
        let expired = chrono::DateTime::parse_from_rfc3339(&self.expires_at).is_ok_and(|t| t < now);
        if expired || self.gone {
            return Status::Expired;
        }
        if self.opened > 0 { Status::Opened } else { Status::Waiting }
    }

    /// fold the server's view into ours. Returns true if the open count went up.
    pub fn merge(&mut self, item: Option<&ShareItem>) -> bool {
        match item {
            Some(i) => {
                let bumped = i.access_count > self.opened;
                self.opened = self.opened.max(i.access_count);
                if let Some(m) = i.max_access_count {
                    self.reads = m;
                }
                if i.is_expired && self.opened < self.reads {
                    self.gone = true;
                }
                bumped
            }
            None => {
                // not listed any more: revoked elsewhere or cleaned up by 1Claw
                self.gone = true;
                false
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Expiry {
    Min15,
    Hour,
    Day,
    Week,
}

impl Expiry {
    pub const ALL: [(Expiry, &'static str); 4] =
        [(Expiry::Min15, "15 min"), (Expiry::Hour, "1 hour"), (Expiry::Day, "24 hours"), (Expiry::Week, "7 days")];

    pub fn duration(self) -> chrono::Duration {
        match self {
            Expiry::Min15 => chrono::Duration::minutes(15),
            Expiry::Hour => chrono::Duration::hours(1),
            Expiry::Day => chrono::Duration::days(1),
            Expiry::Week => chrono::Duration::days(7),
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "15m" | "15min" => Expiry::Min15,
            "1h" | "hour" => Expiry::Hour,
            "24h" | "1d" | "day" => Expiry::Day,
            "7d" | "week" => Expiry::Week,
            _ => return None,
        })
    }

    pub fn at(self) -> String {
        (chrono::Utc::now() + self.duration()).to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
    }
}

fn is_uuid(s: &str) -> bool {
    s.len() == 36
        && s.char_indices().all(|(i, c)| if [8, 13, 18, 23].contains(&i) { c == '-' } else { c.is_ascii_hexdigit() })
}

/// Pull the share id out of whatever the user pasted: a full link, a link
/// with a #fragment, or just the id.
pub fn share_id(input: &str) -> Option<String> {
    input
        .trim()
        .split(|c: char| matches!(c, '/' | '?' | '#' | '=' | '&') || c.is_whitespace())
        .filter(|s| is_uuid(s))
        .last()
        .map(|s| s.to_lowercase())
}

/// "Prod DB password!" -> "prod-db-password"
pub fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.trim().to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let out = out.trim_end_matches('-');
    if out.is_empty() { "secret".into() } else { out.chars().take(40).collect() }
}

pub fn random_hex(n: usize) -> String {
    let mut b = vec![0u8; n.div_ceil(2)];
    if getrandom::fill(&mut b).is_err() {
        // practically never happens, but don't fall over
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
        b.iter_mut().enumerate().for_each(|(i, x)| *x = (t >> (i * 8 % 120)) as u8);
    }
    b.iter().map(|x| format!("{x:02x}")).collect::<String>()[..n].to_string()
}

/// where the shared value lives in the vault
pub fn secret_path(label: &str) -> String {
    format!("share-once/{}-{}", slug(label), random_hex(6))
}

/// "in 23 min" / "3 h ago"
pub fn relative(ts: &str, now: chrono::DateTime<chrono::Utc>) -> String {
    let Ok(t) = chrono::DateTime::parse_from_rfc3339(ts) else { return ts.to_string() };
    let secs = (t.with_timezone(&chrono::Utc) - now).num_seconds();
    let a = secs.unsigned_abs();
    let s = if a < 60 {
        format!("{a} s")
    } else if a < 3600 {
        format!("{} min", a / 60)
    } else if a < 86400 * 2 {
        format!("{} h", a / 3600)
    } else {
        format!("{} days", a / 86400)
    };
    if secs >= 0 { format!("in {s}") } else { format!("{s} ago") }
}

pub fn local_time(ts: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(ts)
        .map(|t| t.with_timezone(&chrono::Local).format("%H:%M:%S").to_string())
        .unwrap_or_else(|_| ts.to_string())
}

pub struct Outgoing {
    pub label: String,
    pub value: String,
    pub email: String,
    pub reads: i64,
    pub expiry: Expiry,
    pub passphrase: String,
    pub ips: String,
    pub cleanup: bool,
}

/// Park the value in the vault, then ask 1Claw for a share link to it.
/// If the share can't be made the secret is removed again.
pub fn create(c: &mut Client, vault_id: &str, o: &Outgoing) -> Result<Record, String> {
    let label = if o.label.trim().is_empty() { "secret".to_string() } else { o.label.trim().to_string() };
    let path = secret_path(&label);
    let expires = o.expiry.at();
    let meta = c.put_secret(vault_id, &path, &o.value, &expires, &label)?;
    let email = o.email.trim();
    let ips: Vec<String> = o.ips.split([',', ' ']).map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect();
    let ns = NewShare {
        email: (!email.is_empty()).then_some(email),
        reads: o.reads.clamp(1, 100),
        expires_at: &expires,
        passphrase: Some(o.passphrase.as_str()),
        ip_allowlist: ips,
    };
    let share = match c.create_share(&meta.id, &ns) {
        Ok(s) => s,
        Err(e) => {
            let _ = c.delete_secret(vault_id, &path);
            return Err(format!("couldn't create the link: {e}"));
        }
    };
    Ok(Record {
        url: if share.share_url.is_empty() { share.id.clone() } else { share.share_url.clone() },
        share_id: share.id,
        label,
        to: if email.is_empty() { "anyone with the link".into() } else { email.to_string() },
        vault_id: vault_id.to_string(),
        secret_id: meta.id,
        path,
        reads: ns.reads,
        created_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        expires_at: share.expires_at.unwrap_or(expires),
        passphrase: !o.passphrase.is_empty(),
        cleanup: o.cleanup,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_id_in_links() {
        let id = "3f2b8c1e-9a4d-4e7f-b6c2-1d0e5a7f9b33";
        assert_eq!(share_id(id).as_deref(), Some(id));
        assert_eq!(share_id(&format!("https://1claw.xyz/share/{id}")).as_deref(), Some(id));
        assert_eq!(share_id(&format!("  https://x.y/s?id={}#k  ", id.to_uppercase())).as_deref(), Some(id));
        assert_eq!(share_id("https://1claw.xyz/share/nope"), None);
    }

    #[test]
    fn slugs() {
        assert_eq!(slug("Prod DB password!"), "prod-db-password");
        assert_eq!(slug("  ---  "), "secret");
        assert!(secret_path("x").starts_with("share-once/x-"));
        assert_eq!(random_hex(6).len(), 6);
    }

    #[test]
    fn status_flow() {
        let now = chrono::Utc::now();
        let mut r = Record { reads: 1, expires_at: (now + chrono::Duration::hours(1)).to_rfc3339(), ..Default::default() };
        assert_eq!(r.status(now), Status::Waiting);
        let item = ShareItem { access_count: 1, max_access_count: Some(1), ..Default::default() };
        assert!(r.merge(Some(&item)));
        assert_eq!(r.status(now), Status::UsedUp);
        assert!(!r.merge(Some(&item)));

        let mut r2 = Record { reads: 2, expires_at: (now - chrono::Duration::minutes(1)).to_rfc3339(), ..Default::default() };
        assert_eq!(r2.status(now), Status::Expired);
        r2.revoked = true;
        assert_eq!(r2.status(now), Status::Revoked);
    }

    #[test]
    fn relative_times() {
        let now = chrono::Utc::now();
        assert_eq!(relative(&(now + chrono::Duration::minutes(30) + chrono::Duration::seconds(5)).to_rfc3339(), now), "in 30 min");
        assert_eq!(relative(&(now - chrono::Duration::hours(3)).to_rfc3339(), now), "3 h ago");
    }
}
