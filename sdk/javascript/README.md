# todayaimail for JavaScript

Read your Gmail inbox and grab verification codes from JavaScript, through a TodayAI Mail server you run yourself.

The Rust server stays the backend. It signs in to Today AI, holds the encrypted sessions, knows which Gmail belongs to which Today account, and reads mail through the owning account. This package is the small client your own bot imports. It speaks the server API, attaches your api key, and hands back plain objects exactly as the server sends them. It uses the built in fetch, so it runs on Node 18 and newer and in modern browsers, and no dependency is installed with it.

## Install

```bash
npm install todayaimail
```

You also need the server running. Grab it from the [TodayAI Mail repository](https://github.com/Yuurisan-N1/TodayAI-Mail), log in with your Today AI account, connect your Gmail in the panel, and set a password in `server.api_key` inside its config.

## Read a verification code

```js
import { TodayAIMail } from "todayaimail";

const mail = new TodayAIMail({
  baseUrl: "http://127.0.0.1:8787",
  apiKey: process.env.TODAYAI_MAIL_API_KEY,
});

const code = await mail.latestOtp({
  from: "security@example.com",
  to: "you@gmail.com",
});
console.log(code);
```

That is the whole flow. `latestOtp` asks for a fresh inbox read, so a cached reply cannot hide a code that just arrived, and returns the newest code or `null` when the mail carries none. Codes may be digits or a mix of letters and digits. The server extracts them and checks them against the mail text before answering, so a code the model invents never reaches you. Keep the api key in an environment variable, never in code you share.

## Browse the inbox

```js
const reply = await mail.inbox({
  from: "security@example.com",
  to: "you@gmail.com",
  subject: "verify",
  unread: true,
  limit: 10,
  fresh: true,
});

for (const message of reply.messages) {
  console.log(message.subject, message.otp, message.urls);
}
```

Every message carries `otp` and `urls` beside the usual subject, date, snippet and unread flag. Read one mail in full by the id from a listing, or by sender and subject:

```js
const full = await mail.getEmail({
  from: "security@example.com",
  subject: "verify your account",
});
console.log(full.message.body_text);
console.log(full.message.otp, full.message.urls);
```

## Accounts

```js
console.log(await mail.health());
console.log(await mail.accounts());
console.log((await mail.gmailAccounts()).gmail_accounts);
```

Accounts come from the server map, so listing them costs no call to Today. One Today account holds up to five Gmail accounts, and the server routes each read to the account that owns the recipient. Log a Today account in, refresh one account by hand, connect another Gmail into a chosen account, or disconnect one by its connection id:

```js
await mail.loginOtp("you@example.com");
await mail.loginVerify("you@example.com", "the code from your email");

await mail.refreshAccount("today-1");

const started = await mail.connectGmail("today-1");
console.log(started.authorization_url);
console.log(await mail.connectStatus(started.state));

await mail.disconnectGmail("the connectionId from gmailAccounts");
await mail.removeAccount("today-2");
```

Open the authorization url in a browser to approve the Gmail, then poll the status until `done` turns true. A full account is refused with a clear error before anything starts.

## Backup, audit and model

```js
import { writeFile } from "node:fs/promises";

const saved = await mail.backup("a long backup password");
await writeFile(saved.filename, JSON.stringify(saved.backup));

console.log(await mail.audit(20));
console.log(await mail.models());
await mail.setModel("qwen3.8-flash");
```

Restore takes the same password and the envelope object from that file, or the raw file text. A wrong password changes nothing on the server.

```js
import { readFile } from "node:fs/promises";

const envelope = JSON.parse(await readFile("todayai-mail-backup.json", "utf8"));
await mail.restore("a long backup password", envelope);
```

## Errors you can act on

Every failure throws a typed error carrying the server status, its error label and its detail sentence:

```js
import { RateLimitedError, SessionExpiredError } from "todayaimail";

try {
  const code = await mail.latestOtp({
    from: "security@example.com",
    to: "you@gmail.com",
  });
  console.log(code);
} catch (error) {
  if (error instanceof SessionExpiredError) {
    console.log("log that Today account in again:", error.detail);
  } else if (error instanceof RateLimitedError) {
    console.log("slow down, the per minute mail limit was hit");
  } else {
    throw error;
  }
}
```

`AuthError` means the api key header was missing or wrong. `ForbiddenError` means a readonly key reached a route it cannot use, which is exactly the key to hand a bot that only reads mail. `NotFoundError` names an account, connection or message that does not exist. `SessionExpiredError` names the Today account whose session Today rejected, and logging that account in again clears it. The timeout is yours to set, in the constructor or on any single call:

```js
const mail = new TodayAIMail({
  baseUrl: "http://127.0.0.1:8787",
  apiKey: process.env.TODAYAI_MAIL_API_KEY,
  timeoutMs: 180000,
});
```

## What this package is not

It holds no Today session, reads no Gmail by itself, and stores nothing. Stop the Rust server and this client has nothing to talk to. That split is deliberate: the backend with your sessions stays on your machine, and this thin client is safe to import anywhere your bot runs. In a browser page the same code works, but remember the api key would be visible to anyone who opens that page, so browser use fits a panel you control, not a public site.

The full route reference lives in the repository docs, and the running server serves the same spec at its docs page. This package is published under the same license as the server.
