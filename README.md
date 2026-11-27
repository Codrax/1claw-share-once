# 1claw-share-once

Send a password to a teammate as a link that works once. The value sits in your [1Claw](https://1claw.co) vault, the link is a real 1Claw share with a read limit and an expiry, and you can see the moment it's opened. After that, the link is dead and the value is deleted.

Stops "DM me the DB password on Slack" for good.

![Link ready](docs/screenshots/link.png)

## What it does

- **Make a link in seconds.** Paste the value, give it a name, pick how long it lasts (15 min, 1 hour, 24 h or 7 days) and how many times it can be opened (1 by default, "burn after reading").
- **Lock it down further if you want:**
  - **only one person:** an email address, so only they can open it
  - **a passphrase:** send it a different way (say it on a call)
  - **an IP allowlist:** e.g. the office network
- **QR code** for opening it on a phone.
- **See when it's opened.** Your sent links update live: *waiting → opened → 🔥 burned*, with the time and IP from the 1Claw audit log, and a notification when it happens.
- **Cleans up after itself.** Once a link is used up or expires, the value is deleted from the vault, so nothing is left behind (you can turn this off).
- **Revoke** a link any time. It stops working immediately.
- **Opening a link needs no account.** The person you send it to pastes it into *Open a link* (or uses the CLI). They're warned first that opening it uses it up, and the clipboard is cleared 30 s after they copy it.

| | |
|---|---|
| ![New link](docs/screenshots/new.png) | ![Opened](docs/screenshots/receive.png) |
| New link: expiry, reads, recipient, passphrase | What the recipient sees |
| ![Burned](docs/screenshots/burned.png) | ![Gone](docs/screenshots/gone.png) |
| The sender's view after it's opened: time, IP, value deleted | Opening it a second time |

![Light theme](docs/screenshots/light.png)

*(screenshots use a fake local 1Claw server)*

## CLI

The same binary works from a terminal or a script:

```sh
echo "$DB_PASSWORD" | share-once send --label "staging db" --expires 1h
share-once send --reads 3 --email alex@acme.dev --passphrase tuna < vpn.conf
share-once open https://1claw.xyz/share/3f2b8c1e-...           # prints the value, uses up a read
share-once list                                                 # your links and their status
```

`send` and `list` use `ONECLAW_API_KEY`, or the key saved with *Remember me* in the app. `open` needs no key.

## How it works

1. The value is stored as a secret at `share-once/<name>-<random>` in a vault you pick, with the same expiry as the link.
2. A share is created for that secret with `max_access_count`, `expires_at` and, if you set them, `email`, `passphrase` and `ip_allowlist`. 1Claw enforces all of these on its side, not the app.
3. The app polls your outbound shares to see the open count, and reads the audit log for times and IPs.
4. When the link is done, the secret is deleted.

The app only keeps share ids, names and times locally (`~/.config/share-once/shares.json`, `0600`). It never stores a value.

| What | Endpoint |
|---|---|
| sign in | `POST /v1/auth/api-key-token` (or `agent-token` for `ocv_` keys) |
| store the value | `PUT /v1/vaults/{id}/secrets/{path}` |
| make the link | `POST /v1/secrets/{secret_id}/share` |
| watch your links | `GET /v1/shares/outbound` |
| open a link (no auth) | `GET /v1/share/{id}`, or `POST` with a passphrase |
| revoke | `DELETE /v1/share/{id}` |
| who opened it | `GET /v1/audit/events?resource_id=...` |
| clean up | `DELETE /v1/vaults/{id}/secrets/{path}` |

## Building

```sh
cargo build --release
```

Linux needs `libxkbcommon-dev libgl1-mesa-dev libwayland-dev` for the GUI.

```
src/
  share.rs   link parsing, status, create flow (unit tested)
  cli.rs     send / open / list
  app.rs ui.rs  the GUI
  api.rs theme.rs  shared with the other 1claw-* apps
```

MIT licensed.
