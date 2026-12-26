import assert from "node:assert/strict";
import { createServer } from "node:http";
import { after, before, test } from "node:test";

import {
  AuthError,
  ForbiddenError,
  NotFoundError,
  RateLimitedError,
  SessionExpiredError,
  TodayAIMail,
} from "../src/index.js";

const seen = [];
let server;
let baseUrl;

function reply(res, status, payload) {
  res.writeHead(status, { "Content-Type": "application/json" });
  res.end(JSON.stringify(payload));
}

before(async () => {
  server = createServer((req, res) => {
    let raw = "";
    req.on("data", (chunk) => {
      raw += chunk;
    });
    req.on("end", () => {
      const body = raw ? JSON.parse(raw) : null;
      seen.push({ method: req.method, url: req.url, key: req.headers["x-api-key"] || null, body });
      if (req.url === "/healthz") return reply(res, 200, { ok: true, connected: true });
      if (req.headers["x-api-key"] === "wrong") {
        return reply(res, 401, { ok: false, error: "unauthorized", detail: "bad api key" });
      }
      if (req.headers["x-api-key"] === "readonly" && req.url.startsWith("/api/backup")) {
        return reply(res, 403, { ok: false, error: "forbidden", detail: "readonly key" });
      }
      switch (req.url) {
        case "/api/session":
          return reply(res, 200, { ok: true, accounts: 1 });
        case "/api/accounts":
          return reply(res, 200, { ok: true, accounts: [{ id: "today-1" }] });
        case "/api/mail/direct/accounts":
          return reply(res, 200, { ok: true, gmail_accounts: [{ email: "you@gmail.com" }] });
        case "/api/mail/inbox":
          return reply(res, 200, {
            ok: true,
            messages: [
              { subject: "Your code", otp: "AB12CD", urls: ["https://example.com/verify"] },
              { subject: "Older", otp: null, urls: [] },
            ],
          });
        case "/api/mail/get":
          return reply(res, 200, { ok: true, message: { body_text: "code AB12CD", otp: "AB12CD", urls: [] } });
        case "/api/login/otp":
          return reply(res, 200, { ok: true, sent: true });
        case "/api/login/verify":
          return reply(res, 200, { ok: true, account_id: "today-1" });
        case "/api/backup":
          return reply(res, 200, { ok: true, filename: "backup.json", backup: { sealed: true } });
        case "/api/restore":
          return reply(res, 200, { ok: true, restored: 1 });
        case "/api/audit?limit=5":
          return reply(res, 200, { ok: true, entries: [] });
        case "/api/mail/list":
          return reply(res, 429, { ok: false, error: "rate_limited", detail: "slow down" });
        case "/api/accounts/remove":
          return reply(res, 404, { ok: false, error: "not_found", detail: "no such account" });
        case "/api/accounts/refresh":
          return reply(res, 502, { ok: false, error: "session_expired", detail: "log in again" });
        default:
          return reply(res, 200, { ok: true });
      }
    });
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  baseUrl = `http://127.0.0.1:${server.address().port}`;
});

after(() => server.close());

function client(apiKey = "full-key") {
  return new TodayAIMail({ baseUrl, apiKey });
}

test("health sends no api key and api routes send it", async () => {
  const mail = client();
  assert.equal((await mail.health()).connected, true);
  assert.equal(seen.at(-1).key, null);
  await mail.session();
  assert.equal(seen.at(-1).key, "full-key");
});

test("accounts and gmail accounts", async () => {
  const mail = client();
  assert.equal((await mail.accounts()).accounts[0].id, "today-1");
  const gmail = await mail.gmailAccounts({ accountId: "today-1", refresh: true });
  assert.equal(gmail.gmail_accounts[0].email, "you@gmail.com");
  assert.deepEqual(seen.at(-1).body, { account_id: "today-1", refresh: true });
});

test("inbox carries otp and urls, latestOtp picks the newest code", async () => {
  const mail = client();
  const inbox = await mail.inbox({ from: "security@example.com", to: "you@gmail.com", limit: 10 });
  assert.equal(inbox.messages[0].otp, "AB12CD");
  assert.deepEqual(inbox.messages[0].urls, ["https://example.com/verify"]);
  const code = await mail.latestOtp({ from: "security@example.com", to: "you@gmail.com" });
  assert.equal(code, "AB12CD");
  assert.equal(seen.at(-1).body.fresh, true);
});

test("getEmail reads one full message", async () => {
  const mail = client();
  const full = await mail.getEmail({ from: "security@example.com", subject: "Your code" });
  assert.equal(full.message.otp, "AB12CD");
});

test("login, backup, restore and audit", async () => {
  const mail = client();
  assert.equal((await mail.loginOtp("you@example.com")).sent, true);
  assert.equal((await mail.loginVerify("you@example.com", "123456")).account_id, "today-1");
  const saved = await mail.backup("a long backup password");
  assert.equal(saved.filename, "backup.json");
  assert.equal((await mail.restore("a long backup password", saved.backup)).restored, 1);
  assert.deepEqual((await mail.audit(5)).entries, []);
});

test("typed errors for 401, 403, 404, 429 and expired sessions", async () => {
  await assert.rejects(client("wrong").accounts(), AuthError);
  await assert.rejects(client("readonly").backup("pw"), ForbiddenError);
  await assert.rejects(client().removeAccount("today-9"), NotFoundError);
  await assert.rejects(client().listMail({ to: "you@gmail.com" }), RateLimitedError);
  await assert.rejects(client().refreshAccount("today-1"), SessionExpiredError);
});

test("a bad base url is refused before any call", () => {
  assert.throws(() => new TodayAIMail({ baseUrl: "ftp://example.com" }), TypeError);
});
