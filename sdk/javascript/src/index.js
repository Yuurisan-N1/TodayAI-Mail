// A thin client for a running TodayAI Mail server.
//
// The Rust server stays the backend. It owns the Today AI sessions, the
// account map and every mail read. This client only speaks its HTTP API
// with the api key header attached and returns the JSON replies as plain
// objects, exactly as the server sends them. It uses the built in fetch,
// so it runs on Node 18 and newer and in modern browsers with no
// dependency at all.

export const VERSION = "0.1.0";

export class TodayAIMailError extends Error {
  constructor(detail, { status = null, error = null, payload = null } = {}) {
    super(detail);
    this.name = new.target.name;
    this.detail = detail;
    this.status = status;
    this.error = error;
    this.payload = payload;
  }

  toString() {
    const parts = [];
    if (this.status !== null) parts.push(String(this.status));
    if (this.error) parts.push(this.error);
    parts.push(this.detail);
    return parts.join(": ");
  }
}

export class BadRequestError extends TodayAIMailError {}
export class AuthError extends TodayAIMailError {}
export class SessionExpiredError extends TodayAIMailError {}
export class ForbiddenError extends TodayAIMailError {}
export class NotFoundError extends TodayAIMailError {}
export class RateLimitedError extends TodayAIMailError {}
export class UpstreamError extends TodayAIMailError {}
export class ConnectionFailedError extends TodayAIMailError {}

function errorFromResponse(status, payload) {
  let error = null;
  let detail = "request failed";
  if (payload && typeof payload === "object") {
    error = payload.error || null;
    detail = payload.detail || payload.message || detail;
  } else if (payload) {
    detail = String(payload);
  }
  const options = { status, error, payload };
  if (error === "session_expired") return new SessionExpiredError(detail, options);
  if (status === 400) return new BadRequestError(detail, options);
  if (status === 401) return new AuthError(detail, options);
  if (status === 403) return new ForbiddenError(detail, options);
  if (status === 404) return new NotFoundError(detail, options);
  if (status === 429) return new RateLimitedError(detail, options);
  if (status >= 500) return new UpstreamError(detail, options);
  return new TodayAIMailError(detail, options);
}

function clean(payload) {
  const out = {};
  for (const [key, value] of Object.entries(payload)) {
    if (value !== undefined && value !== null) out[key] = value;
  }
  return out;
}

export class TodayAIMail {
  // baseUrl is where the Rust server listens, for example
  // http://127.0.0.1:8787 or a tunnel link. apiKey is the
  // server.api_key value from its config, or the readonly key for a
  // bot that only reads mail. timeoutMs defaults to two minutes and
  // can be overridden per call. Mail reads wait on a Today AI chat
  // turn, so keep the timeout generous. fetchImpl lets tests or older
  // runtimes supply their own fetch.
  constructor({ baseUrl = "http://127.0.0.1:8787", apiKey = null, timeoutMs = 120000, fetchImpl = null } = {}) {
    let parsed;
    try {
      parsed = new URL(baseUrl);
    } catch {
      throw new TypeError("baseUrl must be an http or https url");
    }
    if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
      throw new TypeError("baseUrl must be an http or https url");
    }
    this.baseUrl = baseUrl.replace(/\/+$/, "");
    this.apiKey = apiKey;
    this.timeoutMs = timeoutMs;
    this.fetchImpl = fetchImpl || globalThis.fetch;
    if (typeof this.fetchImpl !== "function") {
      throw new TypeError("this runtime has no fetch, pass fetchImpl");
    }
  }

  async request(method, path, { body, query, timeoutMs } = {}) {
    let url = this.baseUrl + path;
    if (query) {
      const params = new URLSearchParams();
      for (const [key, value] of Object.entries(clean(query))) {
        params.set(key, String(value));
      }
      const text = params.toString();
      if (text) url += "?" + text;
    }
    const headers = { Accept: "application/json" };
    const init = { method, headers };
    if (body !== undefined) {
      init.body = JSON.stringify(body);
      headers["Content-Type"] = "application/json";
    }
    if (this.apiKey && path.startsWith("/api/")) {
      headers["X-API-Key"] = this.apiKey;
    }
    const limit = timeoutMs === undefined ? this.timeoutMs : timeoutMs;
    let timer = null;
    if (limit && typeof AbortController !== "undefined") {
      const controller = new AbortController();
      init.signal = controller.signal;
      timer = setTimeout(() => controller.abort(), limit);
    }
    let response;
    let raw;
    try {
      response = await this.fetchImpl(url, init);
      raw = await response.text();
    } catch (cause) {
      throw new ConnectionFailedError(
        `could not reach the TodayAI Mail server at ${this.baseUrl}: ${cause && cause.message ? cause.message : cause}`
      );
    } finally {
      if (timer) clearTimeout(timer);
    }
    let payload = null;
    if (raw) {
      try {
        payload = JSON.parse(raw);
      } catch {
        throw new TodayAIMailError("the server answered with a body that is not JSON", {
          status: response.status,
          payload: raw.slice(0, 200),
        });
      }
    }
    if (response.status >= 400 || (payload && payload.ok === false)) {
      throw errorFromResponse(response.status, payload);
    }
    if (!payload || typeof payload !== "object" || Array.isArray(payload)) {
      throw new TodayAIMailError("the server answered with an unexpected JSON shape", {
        status: response.status,
        payload,
      });
    }
    return payload;
  }

  // Health and session

  health(options = {}) {
    return this.request("GET", "/healthz", options);
  }

  session(options = {}) {
    return this.request("GET", "/api/session", options);
  }

  settings(options = {}) {
    return this.request("GET", "/api/settings", options);
  }

  loginOtp(email, options = {}) {
    return this.request("POST", "/api/login/otp", { ...options, body: { email } });
  }

  loginVerify(email, code, options = {}) {
    return this.request("POST", "/api/login/verify", { ...options, body: { email, code } });
  }

  logout(options = {}) {
    return this.request("POST", "/api/logout", { ...options, body: {} });
  }

  // Accounts

  accounts(options = {}) {
    return this.request("GET", "/api/accounts", options);
  }

  gmailAccounts({ accountId, refresh = false } = {}, options = {}) {
    const body = clean({ account_id: accountId });
    if (refresh) body.refresh = true;
    return this.request("POST", "/api/mail/direct/accounts", { ...options, body });
  }

  refreshAccount(accountId, options = {}) {
    return this.request("POST", "/api/accounts/refresh", { ...options, body: { account_id: accountId } });
  }

  removeAccount(accountId, options = {}) {
    return this.request("POST", "/api/accounts/remove", { ...options, body: { account_id: accountId } });
  }

  connectGmail(accountId, options = {}) {
    return this.request("POST", "/api/mail/direct/connect", {
      ...options,
      body: clean({ account_id: accountId }),
    });
  }

  connectStatus(state, options = {}) {
    return this.request("POST", "/api/mail/direct/connect/status", { ...options, body: { state } });
  }

  disconnectGmail(connectionId, options = {}) {
    return this.request("POST", "/api/mail/direct/disconnect", { ...options, body: { connectionId } });
  }

  // Mail

  mailQuery({ from, to, subject, since, unread, limit, fresh = false } = {}) {
    const body = clean({ from, to, subject, since, unread, limit });
    if (fresh) body.fresh = true;
    return body;
  }

  listMail(query = {}, options = {}) {
    return this.request("POST", "/api/mail/list", { ...options, body: this.mailQuery(query) });
  }

  inbox(query = {}, options = {}) {
    return this.request("POST", "/api/mail/inbox", { ...options, body: this.mailQuery(query) });
  }

  async latestOtp({ from, to, subject, since, unread, limit = 10, fresh = true } = {}, options = {}) {
    const reply = await this.inbox({ from, to, subject, since, unread, limit, fresh }, options);
    for (const message of reply.messages || []) {
      if (message.otp) return message.otp;
    }
    return null;
  }

  getEmail({ id, from, to, subject, date, fresh = false } = {}, options = {}) {
    const body = clean({ id, from, to, subject, date });
    if (fresh) body.fresh = true;
    return this.request("POST", "/api/mail/get", { ...options, body });
  }

  // Backup, audit, model, logs

  backup(password, options = {}) {
    return this.request("POST", "/api/backup", { ...options, body: { password } });
  }

  restore(password, backup, options = {}) {
    return this.request("POST", "/api/restore", { ...options, body: { password, backup } });
  }

  audit(limit = 200, options = {}) {
    return this.request("GET", "/api/audit", { ...options, query: { limit } });
  }

  logs(limit = 200, options = {}) {
    return this.request("GET", "/api/logs", { ...options, query: { limit } });
  }

  clearLogs(options = {}) {
    return this.request("DELETE", "/api/logs", options);
  }

  models(options = {}) {
    return this.request("GET", "/api/models", options);
  }

  setModel(model, options = {}) {
    return this.request("POST", "/api/model", { ...options, body: { model } });
  }
}

export default TodayAIMail;
