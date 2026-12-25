<div align="center">

<img width="100%" alt="header" src="https://capsule-render.vercel.app/api?type=waving&height=210&text=Today%20Gmail%20Bot&fontAlign=50&fontAlignY=36&fontSize=56&desc=Read%20Your%20Gmail%20Through%20a%20Today%20AI%20Account&descAlign=50&descAlignY=58"/>

<img alt="typing" src="https://readme-typing-svg.demolab.com?font=Inter&size=18&duration=3000&pause=650&center=true&vCenter=true&width=900&lines=Today+AI+Login+%7C+Email+OTP;Gmail+Accounts+Direct+%7C+Mail+Read+Through+Chat+Prompts;Local+Web+Panel+%7C+Request+Log+%7C+Cloudflare+Tunnel;Response+Caching+%7C+Proxy+Support"/>

<p>
  <img alt="rust" src="https://img.shields.io/badge/Rust-2021-f74c00?logo=rust&logoColor=white"/>
  <img alt="platform" src="https://img.shields.io/badge/Platform-Today%20AI-111111"/>
  <img alt="build" src="https://github.com/Yuurisan-N1/TodayAI-Mail/actions/workflows/build.yml/badge.svg"/>
  <img alt="author" src="https://img.shields.io/badge/by-Yuurisandesu-111111"/>
</p>

<p>
  <b>Today Gmail Bot</b> is a local web panel and API that reads your Gmail inbox through a Today AI account.<br/>
  It signs in to one or more Today AI accounts with an email code, each holding at most 5 Gmail accounts, keeps a cached map of which Gmail belongs to which Today account so the panel never has to ask Today just to render, and reads messages through the owning account's own Gmail integration by turning each read into a chat prompt and parsing the answer back into structured mail data on a local panel at port 8787. A one command Cloudflare tunnel can publish that panel on a public link when needed.<br/>
  Built and distributed by <b>Yuurisandesu</b>.
</p>

</div>

---

## Table of Contents

- [Requirements](#requirements)
- [Installation](#installation)
- [Configuration](#configuration)
- [Logging In](#logging-in)
- [Running the Bot](#running-the-bot)
- [Run Modes](#run-modes)
- [Cloudflare Tunnel](#cloudflare-tunnel)
- [Using the API](#using-the-api)
- [Web Panel](#web-panel)
- [Interactive Demo](#interactive-demo)
- [Python SDK](#python-sdk)
- [Features](#features)
- [File Structure](#file-structure)
- [Disclaimer](#disclaimer)

---

## Requirements

- Rust stable toolchain, install from rustup.rs
- Git
- A Today AI account with Gmail already connected on the Today side

---

## Installation

### Install Rust

Linux and macOS:

```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
source $HOME/.cargo/env
```

Verify:

```bash
rustc --version
```

Windows:

Download and run the installer from https://rustup.rs, then reopen the terminal and verify:

```cmd
rustc --version
```

Termux on Android:

```bash
pkg update && pkg install proot-distro
proot-distro install ubuntu
proot-distro login ubuntu
```

Then inside Ubuntu:

```bash
apt update && apt install -y curl git build-essential pkg-config libssl-dev
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
source $HOME/.cargo/env
```

### Clone and Build

Clone the repository:

```bash
git clone https://github.com/Yuurisan-N1/TodayAI-Mail.git
cd TodayAI-Mail
```

Build the release binary:

```bash
./run.sh build
```

---

## Configuration

The bot reads `config.json` on startup.

```json
{
  "settings": {
    "sleep_seconds": 3600
  },
  "server": {
    "host": "127.0.0.1",
    "port": 8787,
    "api_key": "",
    "readonly_api_key": "",
    "mail_rate_limit_per_minute": 60
  },
  "mail": {
    "list_cache_seconds": 30,
    "detail_cache_seconds": 300
  }
}
```

| Key | Default | Description |
|---|---|---|
| `server.host` | `127.0.0.1` | Keep this value to keep the panel local, change only if the panel should bind to all interfaces |
| `server.port` | `8787` | Port the panel listens on |
| `server.api_key` | empty | Password required in the `X-API-Key` header on every `/api/*` request; required before a non loopback bind or the tunnel, and the saved session is encrypted under it |
| `server.readonly_api_key` | empty | Optional second password for the same header that only reaches the read routes (session, mail, models, settings) and gets `403` elsewhere; hand this one to bots that only read mail |
| `server.mail_rate_limit_per_minute` | `60` | Mail requests allowed per minute per key identity, full and readonly counted separately; zero disables the limit |
| `mail.list_cache_seconds` | `30` | How long a list or inbox answer is cached before asking Today AI again |
| `mail.detail_cache_seconds` | `300` | How long a single full email answer is cached |
| `settings.sleep_seconds` | `3600` | Reserved pacing value, not used by the run loop directly |

Three environment variables override the file when set and non empty: `TODAYAI_HOST`, `TODAYAI_PORT` and `TODAYAI_API_KEY`. They exist for container deployment, where the bind host differs from the mounted config and the api key is better passed as a secret. The non loopback rule is unchanged: binding anything but loopback still refuses to start until an api key is set.

Proxy, optional, in `proxy.txt`:

```
http://user:pass@host:port
socks5://user:pass@host:port
```

An empty `proxy.txt` means every request to Today AI goes direct. With a proxy set it covers every Today request, including the login email code send and verify calls, not only chat and connector traffic.

---

## Logging In

Several Today AI accounts can be connected at once, each holding at most 5 Gmail accounts. Repeat the login with another email to add another account. This bot only talks to Today AI, it never talks to Google.

Step one, request the code:

```bash
./run.sh login --email name@example.com
```

Step two, submit the code from the inbox:

```bash
./run.sh login-verify --code 123456
```

The session is saved encrypted per account under `database/sessions/`, and the account map in `database/accounts.json` records which Gmail belongs to which Today account. Logging in with a new email adds an account; logging in with a known email refreshes that entry. After a cli login the Gmail list of that account is read once into the map.

The same two steps are available from the panel itself under Account, Connect Today account, without touching the terminal.

---

## Running the Bot

Make `run.sh` executable first on Linux or macOS:

```bash
chmod +x run.sh
```

Linux or macOS:

```bash
./run.sh run
```

Then open http://127.0.0.1:8787 in a browser.

For background mode:

```bash
./run.sh bg
tail -f todaygmail.log
```

For a detached screen session:

```bash
./run.sh screen
screen -r todaygmail
```

Press `Ctrl+C` once to stop the bot cleanly when running in foreground.

---

## Run Modes

| Mode | Command | Description |
|---|---|---|
| run | `./run.sh run` | Start the local panel and API in foreground |
| login | `./run.sh login --email name@example.com` | Send a Today AI sign in code to the given email |
| login verify | `./run.sh login-verify --code 123456` | Submit the code and save the session |
| probe | `./run.sh probe [account]` | Check one or every saved Today session, `--chat` adds one test chat message each |
| accounts | `./run.sh accounts [--json]` | List Today accounts, Gmail slots, expiry state and last check from the map |
| list | `./run.sh list [--json]` | List every connected Gmail account from the map |
| refresh | `./run.sh refresh [account]` | Re-read one Today account, or every account one by one, into the map |
| remove | `./run.sh remove <account> [--yes]` | Remove one Today account and its saved session |
| inbox | `./run.sh inbox --to you@gmail.com [--from sender@example.com] [--limit 10]` | Read an inbox with subject, since, unread and fresh filters, otp and urls shown |
| get | `./run.sh get <id>` | Read the full body of one email |
| connect | `./run.sh connect <account>` | Print a Google OAuth link and wait for the Gmail to land in that Today account |
| disconnect | `./run.sh disconnect <gmail>` | Disconnect one Gmail account by address or connection id |
| backup | `./run.sh backup [--out file]` | Write an encrypted backup of the map and every session, password prompted without echo |
| restore | `./run.sh restore <file>` | Restore an encrypted backup, replacing the current accounts after confirmation |
| audit | `./run.sh audit [--limit 20]` | Show the newest audit log entries |
| model | `./run.sh model [name]` | Show the selected and available models, or select one |
| tunnel | `./run.sh tunnel` | Start a Cloudflare tunnel for the panel |
| status | `./run.sh status` | Show the current tunnel link if one is live |
| bg | `./run.sh bg` | Run in background with a log file |
| screen | `./run.sh screen` | Run inside a detached screen session |
| stop | `./run.sh stop` | Stop the running panel |
| stop tunnel | `./run.sh stop tunnel` | Stop the Cloudflare tunnel only |
| build | `./run.sh build` | Build the release binary only |

Account selectors accept the local id from the accounts command, for example `today-2`, or the Today account email. Read commands accept `--json` for scripting. The cli calls the same core functions as the panel, so the cached map rules hold: accounts and list never call Today, and the connector api is touched only on login, connect finish, explicit refresh, or hunting a Gmail that is not in the map yet. Backup and restore passwords are prompted without echo and never logged; scripts may set `TODAYAI_BACKUP_PASSWORD` instead. Destructive commands ask first and accept `--yes`.

---

## Cloudflare Tunnel

A Cloudflare quick tunnel can publish the local panel on a public https link without a Cloudflare account.

```bash
./run.sh tunnel
```

The bot downloads the right `cloudflared` build for the current platform into `bin/` the first time it is needed, then starts it against the configured port and prints the public link. The same link is shown by:

```bash
./run.sh status
```

Stop the tunnel with:

```bash
./run.sh stop tunnel
```

The tunnel refuses to start until `server.api_key` is set in config.json, because the tunnel link is public and every `/api/*` request must carry that password in an `X-API-Key` header. Still treat the link as private and close the tunnel when it is not needed.

---

## Using the API

Every mail route needs a Today AI session to already be connected through login.

List every linked Gmail account recognised by Today AI:

```bash
curl -X POST http://127.0.0.1:8787/api/mail/list \
  -H "Content-Type: application/json" \
  -d '{}'
```

List messages between a sender and a recipient:

```bash
curl -X POST http://127.0.0.1:8787/api/mail/inbox \
  -H "Content-Type: application/json" \
  -d '{"from":"sender@example.com","to":"you@gmail.com","limit":20}'
```

Every listed or fetched email also carries extracted `otp` and `urls`
fields, so a bot can read the verification code or link directly without
parsing the body:

```json
{ "otp": "A7K9-2QX4", "urls": ["https://example.com/verify?token=abc"] }
```

`otp` is `null` and `urls` is an empty array when the email has neither.
Codes may be numeric or alphanumeric. Both fields are validated locally
against the subject, snippet, or body before they are returned.

Read one full email by its id, or by its sender, recipient, subject, and date:

```bash
curl -X POST http://127.0.0.1:8787/api/mail/get \
  -H "Content-Type: application/json" \
  -d '{"id":"the id returned by list or inbox"}'
```

Other routes:

| Method | Path | Description |
|---|---|---|
| GET | `/healthz` | Process health and whether a Today AI session is connected |
| GET | `/api/session` | Connected email and current tunnel state |
| GET | `/api/models` | Models available to the connected Today AI account |
| POST | `/api/model` | Switch the model used for mail prompts |
| GET | `/api/accounts` | Today accounts with their Gmail grouped, from the cached map, readonly key allowed |
| POST | `/api/accounts/refresh` | Re-read one Today account from the connector api into the map, full key only |
| POST | `/api/accounts/remove` | Remove one Today account and its saved session, full key only |
| POST | `/api/backup` | Encrypted backup of the account map and every session under a backup password, full key only |
| POST | `/api/restore` | Restore accounts and sessions from an encrypted backup, replacing current data, full key only |
| POST | `/api/mail/direct/accounts` | Connected Gmail accounts, limits and connection ids, from the cached map, readonly key allowed |
| POST | `/api/mail/direct/connect` | Start connecting a Gmail account into the Today account named by account_id, full key only |
| POST | `/api/mail/direct/connect/status` | Poll a Gmail connect flow, full key only |
| POST | `/api/mail/direct/disconnect` | Disconnect one Gmail account by connectionId, full key only |
| GET | `/api/logs` | Recent request log entries |
| DELETE | `/api/logs` | Clear the request log |
| GET | `/api/audit` | Api access audit entries, full key only |
| GET | `/api/settings` | Current config and connection state |

The full reference with every field is in `docs/API.md`. A machine readable
OpenAPI 3.0 spec is in `openapi.yaml` at the repo root, served by the running
server at `GET /openapi.yaml`, with an interactive Swagger UI page at
`GET /docs`. Both are public and only describe the endpoints; every `/api/*`
route still requires the `X-API-Key` header, which the docs page asks for
through its Authorize button and sends only to this server.

---

## Web Panel

Open http://127.0.0.1:8787 in a browser. Set `server.api_key` in config.json to a password only you know: every `/api/*` request then needs it in an `X-API-Key` header, and the panel asks for it once and remembers it in the browser. With an empty api key the server only binds `127.0.0.1` and the tunnel will not start. An optional `server.readonly_api_key` reaches only the read routes and gets `403` on login, logout, model changes, logs and the audit trail. Every `/api/*` call is recorded in `database/audit.jsonl` with time, client ip, method, path, which key identity was used and the status, never the key value or any mail content; read it back with `GET /api/audit` using the full key.

The panel lets you add and remove Today AI accounts, connect Gmail into a specific account card (a full card disables its connect button), see a card marked when its Today session has expired and log that account in again, download or restore an encrypted backup, browse and search mail without typing any curl command, read a full email in a readable view, pick the model used for mail prompts, and watch the live request log with timing and status for every call the panel itself makes.

---

## Interactive Demo

The admin panel can be published as a static GitHub Pages demo that
behaves like the real thing against sample data simulated in the
browser: account cards with Gmail slots, inbox search with otp and
urls extraction, connect and disconnect per card, expired session
relogin, backup and restore, request log, docs examples, dark and
light themes, and all seven panel languages. No backend, api key, or
real account is involved, and state resets on reload.

See [demo/README.md](demo/README.md) for how it is assembled and the
one time GitHub Pages settings step that publishes it.

---

## Python SDK

A thin Python client lives in [sdk/python](sdk/python), so a bot can read mail and grab a verification code without writing HTTP calls and JSON parsing from scratch. The Rust server stays the backend with the sessions and the account map; the package only speaks its API with the api key header attached and returns the replies as plain dictionaries. It installs with no extra dependency, the standard library does all the work.

```bash
pip install todayaimail
```

```python
from todayaimail import TodayAIMail

mail = TodayAIMail("http://127.0.0.1:8787", api_key="your password")
code = mail.latest_otp(from_="security@example.com", to="you@gmail.com")
print(code)
```

Inbox filters, full message reads, account listing, Gmail connect and disconnect, backup and restore, the audit trail and model switching are all wrapped, with typed errors for a wrong key, a rate limit and an expired Today session. See [sdk/python/README.md](sdk/python/README.md) for the full guide.

## Features

### Today AI Login
Today AI accounts are connected using an email one time code, as many as needed. Each account gets a local id like `today-1`, its session cookie is saved encrypted at rest in `database/sessions/today-1.json` under a key derived from `server.api_key` (or a generated `database/session.key` when no api key is set), and only a few sessions stay loaded in memory while the rest sleep on disk. Logging in with a new email adds an account, logging in with a known email refreshes that entry. The old single session file `database/login-state.json` migrates into the map as the first account automatically, without logging out.

### Gmail Access Through Today AI
The bot never talks to Google or to any Gmail API directly. Listing, connecting and disconnecting Gmail accounts runs through the Today connector api directly, no chat prompt involved. Reading messages is turned into a plain language instruction, sent to the Today AI account that owns the recipient Gmail as a fresh chat turn, with requests to the same account queued instead of bursting while different accounts run side by side, and the account's own Gmail integration on the Today side supplies the actual data.

That means message reading is a chat prompt to an LLM, not a deterministic Gmail search. Results can be wrong or incomplete: a message can be missed, a snippet can be paraphrased, and the recipient filter is not a strict access boundary by itself. What the server does enforce is routing: a recipient Gmail that is not in the account map, and still unknown after the one by one connector check, is rejected with a clear error, never silently read through the closest or only connected account, and the prompt itself orders an exact recipient match with no substitution. Extracted `otp` and `urls` values are validated in Rust against the returned mail text before they reach the caller, so a code the model invents becomes `null`, but a code the model misses stays missed. Treat the answer as a convenience read, not as proof of what the mailbox holds.

### Structured Parsing with Repair
The chat answer is expected back as JSON in a fixed shape. If the first answer cannot be parsed, the bot asks once more with the same question and the broken answer attached, asking specifically for the same shape again, before giving up.

### Account Map and List
`database/accounts.json` is the persistent map of Today accounts, their Gmail connections, slot limits and when each entry was last checked. The panel, the accounts route, an empty body list call and mail routing all read this map, so opening the panel or switching tabs never calls Today. The connector api is only read when a Today account finishes logging in, when a Gmail connect through the panel finishes (only that account is refreshed), or when the operator presses the refresh button on one account card. A disconnect updates the map locally because the connection id is already known. Today allows at most 5 Gmail accounts per Today account, so 100 Gmail accounts means 20 Today accounts in the map, still with no connector call per request. A mail request for a Gmail missing from the map, connected outside the panel for example, checks accounts one by one with a pause between them, stops when found, and writes what it learned back into the map.

### Expired Session Detection
Detection is passive, with no polling and no extra calls to Today. When a mail, refresh, connect or disconnect call is answered by Today rejecting that account session, the entry is marked `session_expired` in the map with the time it failed. Network failures and rate limits never mark an account. The panel card shows the expired label and a log in again button with the account email filled in, other accounts keep working, and mail requests for that account Gmail answer a clear `401` with error `session_expired` until a fresh login, or a successful connector check, clears the mark.

### Encrypted Backup and Restore
Session files are encrypted under a key derived from this machine `server.api_key`, so copying the database folder to a machine with a different api key leaves unreadable files. `POST /api/backup` and the Account tab instead seal the account map and every session into one versioned backup file under a password chosen for the backup alone, derived with PBKDF2 HMAC SHA256 at 600000 iterations and encrypted with ChaCha20 Poly1305. The password is never stored or logged and no api key or config secret goes inside. `POST /api/restore` opens the file with its password and replaces the current accounts and sessions, writing sessions back encrypted under this machine api key; a wrong password changes nothing. Both routes are full key only, the readonly key gets `403`. If the backup password is forgotten, the backup cannot be opened.

### Inbox Search
Messages between a chosen sender and a chosen recipient are listed with the subject, the date, a short snippet, the message id, and extracted `otp` and `urls` fields. Optional subject, since, and unread filters narrow the list. Every listed message is also kept in an on disk index so a later detail request can find it again by id alone.

### Full Message Read
A single email can be fetched either by its id from a previous list, or directly by its sender, recipient, subject, and date. The full body is returned, together with the extracted `otp` code (or `null`) and `urls` list.

### Response Caching
A list answer is cached for a configurable number of seconds, and a single message answer is cached separately for longer, so the same question asked twice in a short window does not need a second chat turn. Send `"fresh": true` on a mail request to bypass the cache when polling for a one time code. Mail routes are rate limited per key identity (`server.mail_rate_limit_per_minute`, default 60, full and readonly counted separately, zero disables it), so a leaked key cannot spam Today prompts and burn the account quota.

### Model Selection
The model used for every mail prompt can be read and changed through the API or the panel, and the chosen model is remembered across restarts.

### Request Log
Every call the panel itself handles is recorded with its method, its path, its status, its timing in milliseconds, and a short note, both in memory for the panel view and appended to a log file on disk.

### Cloudflare Tunnel
A single command downloads cloudflared for the current platform if needed and opens a public link to the local panel with no Cloudflare account required.

### Proxy Support
An optional proxy in `proxy.txt` routes every request made to Today AI, the login email code send and verify calls included. Leaving the file empty connects directly.

### Docker Support
A Dockerfile and a compose file are included for container deployment, with the database folder and config mounted so the sessions, the account map, the cache, and the log stay on the host. Inside the container the server binds `0.0.0.0` through `TODAYAI_HOST`, because a loopback bind inside a container cannot be reached through a published port. The api key rule is not relaxed for that bind: compose refuses to start until `TODAYAI_API_KEY` is set in the shell or a `.env` file, and the port is published on host loopback only.

```bash
TODAYAI_API_KEY="a long password only you know" docker compose up -d --build
```

Keep the same api key value across restarts, the saved sessions are encrypted under it. The api key is a password in a header, it does not encrypt traffic, so do not publish the port beyond loopback without a reverse proxy serving HTTPS, or the tunnel, in front of it.

---

## File Structure

```text
TodayAI-Mail/
├── .github/
│   └── workflows/
│       └── build.yml                    # CI: 3-platform matrix build
├── assets/
│   ├── icon.ico                         # Windows binary icon
│   ├── icon.png                         # App icon
│   └── web/
│       ├── docs.html                    # Swagger UI page served at /docs
│       ├── index.html                   # Panel shell
│       ├── css/
│       │   ├── glass.css                # Glass-style panel components
│       │   ├── layout.css               # Panel layout and responsive grid
│       │   ├── motion.css               # Panel animation and transition rules
│       │   └── tokens.css               # Panel color and spacing tokens
│       └── js/
│           ├── api.js                   # Panel API client, fetch wrappers for every route
│           ├── components.js            # Reusable panel UI pieces
│           ├── i18n.js                  # Panel interface translations
│           ├── main.js                  # Panel state, routing, and event handling
│           ├── prefs.js                 # Panel theme and language persistence
│           └── store.js                 # Shared panel state store
├── sdk/
│   └── python/                         # Python client package, pip install todayaimail
├── docs/
│   └── API.md                           # Full API reference for every route
├── openapi.yaml                         # OpenAPI 3.0 spec, served at /openapi.yaml with Swagger UI at /docs
├── src/
│   ├── backup.rs                        # Encrypted backup and restore of map and sessions
│   ├── accounts.rs                      # Persistent Today to Gmail map, routing and legacy migration
│   ├── gmail/
│   │   ├── cache.rs                     # Time-based response cache
│   │   ├── mod.rs
│   │   ├── parse.rs                     # JSON parsers for list, get, and account answers
│   │   ├── prompt.rs                    # Prompt text builders sent to Today AI
│   │   └── service.rs                   # Core state, caching, and mail logic
│   ├── net/
│   │   ├── cloudflared.rs               # Cloudflare tunnel download, start, stop, status
│   │   ├── mod.rs
│   │   └── proxy.rs                     # Proxy loader
│   ├── support/
│   │   ├── audit.rs                     # Api access audit log, jsonl with rotation
│   │   ├── banner.rs                    # ASCII banner and terminal title
│   │   ├── consts.rs                    # File path constants
│   │   ├── error.rs                     # Error types and HTTP status mapping
│   │   ├── log.rs                       # Colored log helpers
│   │   └── mod.rs
│   ├── today/
│   │   ├── auth.rs                      # Email code request and verification against Today AI
│   │   ├── chat.rs                      # Chat turn sender and reply poller
│   │   ├── client.rs                    # Today AI HTTP client and device identity
│   │   ├── mod.rs
│   │   ├── model.rs                     # Model list fetch and selection
│   │   └── session.rs                   # Session file read, write, and pending login state
│   ├── config.rs                        # Config loader and schema
│   ├── cli.rs                           # Terminal commands, same core functions as the panel
│   ├── main.rs                          # Entry point and mode dispatch
│   ├── server.rs                        # HTTP routes for the panel and the API
│   └── web.rs                           # Embedded panel asset server
├── .dockerignore
├── .gitignore
├── build.rs                             # Build script, embeds the Windows icon
├── Cargo.lock
├── Cargo.toml                           # Project manifest and dependencies
├── config.json                          # Server, cache, and pacing settings
├── docker-compose.yml                   # Compose file, mounts the working directory
├── Dockerfile                           # Container image
├── FEATURES.md                          # Feature status notes
├── HOWTO.txt                             # Quick start guide
├── LICENSE                               # License file
├── Makefile                              # make targets: build, release, run, start, clean, size
├── proxy.txt                             # Proxy list, optional
├── README.md                             # This file
├── run.bat                               # Windows run helper, same modes as run.sh
├── run.sh                                # Run helper forwarding every cli command
└── SECURITY.md                           # Deployment security notes
```

---

## Disclaimer

This tool is built for educational and technical exploration purposes. Use it wisely and at your own responsibility.

---

<div align="center">
<img width="100%" alt="footer" src="https://capsule-render.vercel.app/api?type=waving&height=120&section=footer"/>
</div>