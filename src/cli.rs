// Headless commands, handy for scripts. No args opens the app.
//
//   echo "$PW" | share-once send --label "db password" --expires 1h
//   share-once open https://.../share/<id> [--passphrase P]
//   share-once list

use crate::api::{Client, Credentials, KeyKind, OpenError, open_share};
use crate::config::{self, Settings};
use crate::share::{self, Expiry, Outgoing};
use std::io::{IsTerminal, Read};

const HELP: &str = "share-once: one-time secret links through 1Claw

usage:
  share-once                         open the app
  share-once send [options]          read a value from stdin, print a link
      --label TEXT    what it is (shown to you, used in the vault path)
      --expires T     15m, 1h, 24h or 7d (default 1h)
      --reads N       how many times it can be opened (default 1)
      --email ADDR    only this person can open it
      --passphrase P  also require a passphrase
      --vault NAME    vault to keep it in (default: the one picked in the app)
  share-once open LINK [--passphrase P]   print a shared value (uses up a read)
  share-once list                    links you've sent and their status

send/list use ONECLAW_API_KEY, or the key saved with 'remember me'.
open needs no account.";

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1).cloned())
}

fn base_url(s: &Settings) -> String {
    std::env::var("ONECLAW_BASE_URL").unwrap_or_else(|_| s.base_url.clone())
}

fn client(s: &Settings) -> Result<Client, String> {
    let key = std::env::var("ONECLAW_API_KEY")
        .ok()
        .filter(|k| !k.trim().is_empty())
        .or_else(|| (!s.api_key.is_empty()).then(|| s.api_key.clone()))
        .ok_or("no api key: set ONECLAW_API_KEY or use 'remember me' in the app")?;
    let kind = if key.starts_with("ocv_") { KeyKind::Agent } else { KeyKind::User };
    let mut c = Client::new(Credentials { base_url: base_url(s), kind, api_key: key.trim().to_string() });
    c.login()?;
    Ok(c)
}

fn fail(e: &str) -> i32 {
    eprintln!("share-once: {e}");
    1
}

pub fn run(args: &[String]) -> Option<i32> {
    let cmd = args.get(1)?.as_str();
    let rest = &args[2..];
    let s = Settings::load();
    Some(match cmd {
        "-h" | "--help" | "help" => {
            println!("{HELP}");
            0
        }
        "send" => send(&s, rest),
        "open" => {
            let Some(link) = rest.iter().find(|a| !a.starts_with("--")) else { return Some(fail("open needs a link")) };
            let Some(id) = share::share_id(link) else { return Some(fail("that doesn't look like a share link")) };
            match open_share(&base_url(&s), &id, flag(rest, "--passphrase").as_deref()) {
                Ok(o) => {
                    print!("{}", o.value);
                    if std::io::stdout().is_terminal() {
                        println!();
                    }
                    if let Some(m) = o.max_access_count {
                        eprintln!("opened {}/{m}{}", o.access_count, if o.access_count >= m { ", the link is now dead" } else { "" });
                    }
                    0
                }
                Err(OpenError::Gone) => fail("already opened, expired or revoked"),
                Err(OpenError::NeedsPassphrase) => fail("this link needs --passphrase"),
                Err(OpenError::Locked) => fail("too many wrong passphrases, the link is locked"),
                Err(OpenError::Other(e)) => fail(&e),
            }
        }
        "list" => {
            let mut recs = config::load_records();
            if let Ok(mut c) = client(&s)
                && let Ok(items) = c.outbound()
            {
                let now = chrono::Utc::now();
                for r in recs.iter_mut().filter(|r| !r.status(now).done()) {
                    r.merge(items.iter().find(|i| i.id == r.share_id));
                }
                // same cleanup the app does
                for r in recs.iter_mut().filter(|r| r.cleanup && !r.cleaned && r.status(now).done()) {
                    r.cleaned = c.delete_secret(&r.vault_id, &r.path).is_ok();
                }
                config::save_records(&recs);
            }
            let now = chrono::Utc::now();
            for r in &recs {
                println!("{:<9} {}/{}  {:<28} {}", r.status(now).label(), r.opened, r.reads, r.label, r.url);
            }
            0
        }
        _ => return None,
    })
}

fn send(s: &Settings, rest: &[String]) -> i32 {
    let mut value = String::new();
    if std::io::stdin().is_terminal() {
        eprintln!("paste the value, then ctrl-d:");
    }
    if std::io::stdin().read_to_string(&mut value).is_err() || value.trim().is_empty() {
        return fail("nothing on stdin");
    }
    // a trailing newline from echo is almost never part of the secret
    let value = value.strip_suffix('\n').map(|v| v.strip_suffix('\r').unwrap_or(v)).unwrap_or(&value).to_string();
    let expiry = match flag(rest, "--expires") {
        Some(e) => match Expiry::parse(&e) {
            Some(x) => x,
            None => return fail("--expires takes 15m, 1h, 24h or 7d"),
        },
        None => Expiry::Hour,
    };
    let mut c = match client(s) {
        Ok(c) => c,
        Err(e) => return fail(&e),
    };
    let vaults = match c.vaults() {
        Ok(v) => v,
        Err(e) => return fail(&e),
    };
    let want = flag(rest, "--vault");
    let vault = match &want {
        Some(n) => vaults.iter().find(|v| &v.name == n || &v.id == n),
        None => vaults.iter().find(|v| v.id == s.vault).or(vaults.first()),
    };
    let Some(vault) = vault else { return fail("no vault to keep it in") };
    let o = Outgoing {
        label: flag(rest, "--label").unwrap_or_default(),
        value,
        email: flag(rest, "--email").unwrap_or_default(),
        reads: flag(rest, "--reads").and_then(|r| r.parse().ok()).unwrap_or(1),
        expiry,
        passphrase: flag(rest, "--passphrase").unwrap_or_default(),
        ips: String::new(),
        cleanup: s.cleanup,
    };
    match share::create(&mut c, &vault.id, &o) {
        Ok(r) => {
            println!("{}", r.url);
            eprintln!("{} read{}, expires {}", r.reads, if r.reads == 1 { "" } else { "s" }, share::relative(&r.expires_at, chrono::Utc::now()));
            let mut recs = config::load_records();
            recs.insert(0, r);
            config::save_records(&recs);
            0
        }
        Err(e) => fail(&e),
    }
}
