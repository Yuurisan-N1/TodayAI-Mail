# Security

The panel holds a live Today session cookie, so this file states what it
protects, what it does not, and how to deploy it without leaking the account.

## Threat model

The panel assumes:

- the operator is trusted and runs it on a host only they control
- the network between the panel and the Today upstream is not trusted, so it is TLS
- the local disk is trusted once the file permissions are right

The panel does not assume:

- that the upstream never changes its shapes
- that a tunnel link can be published anywhere without leaking the account

## Secrets in play

| secret | where it lives | who can read it |
| --- | --- | --- |
| Today session cookies | `database/sessions/<account-id>.json`, one encrypted file per Today account | the panel process, the operator |
| local session key | `database/session.key`, only when no api key is set | the panel process, the operator |
| account map | `database/accounts.json`, Today emails, Gmail addresses, connection ids, slot limits, last checked times, no cookies or keys | the panel process, the operator |
| api keys | `config.json` (`server.api_key`, `server.readonly_api_key`) | the panel process, the operator |
| bearer token | memory only, per session | the panel process |
| proxy url | `proxy.txt` | the panel process, the operator |

Each session file under `database/sessions/` is written with owner only
permission on unix and the session inside it is encrypted with
ChaCha20-Poly1305 under a key derived
with HKDF-SHA256 from `server.api_key`, with a random salt and nonce per
save. A plaintext session file from an older version is read once and
rewritten encrypted automatically, so upgrading never logs you out. When
`server.api_key` is empty (loopback mode) a random local key is generated
into `database/session.key` with owner only permission and used instead;
that protects the session file copied on its own, but anyone who can read
both files can decrypt, so setting an api key is the stronger mode. When
an api key is set later, the session is re-encrypted under it on next
load. Changing `server.api_key` to a different value makes the saved
sessions unreadable and you log in again with a fresh code. Treat
`config.json` like a password file, since the api key now also unlocks
the saved session.

```bash
chmod 600 database/accounts.json database/sessions/*.json database/session.key database/audit.jsonl proxy.txt config.json
chmod 700 .
```

`.gitignore` already excludes `database/`, `proxy.txt`, `bin/` and `*.log`.

## What the panel does

- the session cookie is never written to the log, only the account email appears
- the request log stores method, path, status and timing, not the body and not the prompt
- `requests.jsonl` is created by the process itself, with the process umask
- the default bind is `127.0.0.1`; with an empty `server.api_key` the server refuses a non loopback bind and the tunnel refuses to start, and with an api key set every `/api/*` route requires the `X-API-Key` header
- an optional `server.readonly_api_key` reaches only the read routes (session, accounts, mail list, direct accounts, inbox and get, models, redacted settings) and gets `403` on login, logout, account refresh and remove, backup and restore, Gmail connect and disconnect, model changes, logs and the audit trail, so it is the key to hand to a bot that only reads mail
- every `/api/*` call is appended to `database/audit.jsonl` with time, client ip, method, path, which key identity was used (full, readonly or rejected) and the response status; key values, bodies, email content and login codes are never recorded, the file rotates at 1 MiB keeping one previous generation, and `GET /api/audit` (full key only) reads it back
- the cli runs with local file access, so anyone who can run it on this machine already holds the account map and sessions; backup and restore passwords are prompted without echo, never logged, and only taken from the TODAYAI_BACKUP_PASSWORD environment variable when a script sets it on purpose
- transport to the upstream is TLS, no openssl dependency
- the container runs a single static binary with no shell tooling in the layer

## What the panel does not do

- the api keys are shared passwords in config.json, sent as the `X-API-Key` header; there is no per user account, and rotating `server.api_key` means logging in again because the saved session is encrypted under it
- the audit trail records the direct client ip; behind the tunnel that is loopback, with the first `X-Forwarded-For` value kept alongside when a proxy sends one, and that header can be spoofed by a direct caller
- no csrf token; with an api key set the custom `X-API-Key` header cannot be attached by a cross origin form, and with an empty key the server is loopback only
- message reading is a chat prompt to the Today LLM, not a deterministic Gmail search, so results can be wrong or incomplete and the recipient filter is not a strict access boundary by itself; routing does reject a recipient Gmail that is not in the account map instead of reading the closest account, and extracted otp and urls values are validated in Rust against the returned mail text, but a message or code the model misses stays missed
- the api key does not encrypt traffic; it is a password sent in the `X-API-Key` header over plain HTTP, so anyone who can observe an untrusted network path can read the key and the mail answers. Keep the server on loopback, or put a reverse proxy serving HTTPS, or the tunnel, in front of it. Never publish the plain HTTP port directly to an untrusted network
- rate limiting covers the login routes (5 code sends and 10 verify tries per email per minute) and the mail routes (`server.mail_rate_limit_per_minute`, default 60 per key identity with full and readonly counted separately, zero disables it), so a leaked key cannot spam Today prompts without bound; it is a quota guard, not a substitute for keeping the keys secret

## Deploying it

Pick one:

```bash
# local only, reachable from this host
./run.sh run
```

A tunnel publishes the panel on a public trycloudflare link. It refuses to
start until `server.api_key` is set, and with a key set every `/api/*` route
requires the `X-API-Key` header, so the link alone does not read the
connected Gmail; the panel shell, `/healthz`, `/docs` and `/openapi.yaml`
stay public and carry no account data. Still treat the link as private,
never share the api key with it, and stop the tunnel when it is not needed:

```bash
./run.sh tunnel    # prints the link
./run.sh stop tunnel
```

Docker: the container binds `0.0.0.0` inside its own network namespace
through `TODAYAI_HOST`, or the published port would reach nothing, and
the api key rule still applies to that bind, so compose requires
`TODAYAI_API_KEY` before it starts. Keep the published port on host
loopback and the data folder at `600`, and put a reverse proxy serving
HTTPS, or the tunnel, in front before reaching it from anywhere else.
The api key alone does not encrypt the traffic.

```yaml
ports:
  - "127.0.0.1:8787:8787"
```

## Reporting

If the session leaks, rotate in this order:

1. sign out the account in the Today app, which kills the session cookie
2. run `./run.sh stop`, then delete that account session file
   `database/sessions/<account-id>.json` and remove its entry from the
   account map `database/accounts.json`; for a full reset delete the
   whole `database/sessions/` folder and `database/accounts.json`
3. log in again with a fresh code
4. clear `database/requests.jsonl` and `database/audit.jsonl` if they
   hold anything private, and rotate `server.api_key` if it may have
   leaked with the session


## Encrypted backup

`POST /api/backup` seals the account map and every Today session into one
versioned file under a password chosen for the backup alone. The key is
derived with PBKDF2 HMAC SHA256 at 600000 iterations with a random salt,
and the bundle is encrypted with ChaCha20 Poly1305. The password is never
stored, never written to the request log or audit log, and the backup
contains no api key, readonly key or other config secret. Anyone holding
the file still needs the password, and guessing it offline is deliberately
expensive; use a long password anyway. `POST /api/restore` replaces the
current accounts and sessions only after the file opens and validates, so
a wrong password changes nothing. Both routes need the full key; the
readonly key gets `403`. A forgotten backup password cannot be recovered.

Expired Today sessions are detected passively: only an answer where Today
itself rejects a session marks that account `session_expired` in the map.
No polling checks sessions, and network failures or rate limits never
mark an account.
