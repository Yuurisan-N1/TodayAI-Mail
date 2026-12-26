export const VERSION: string;

export interface TodayAIMailOptions {
  baseUrl?: string;
  apiKey?: string | null;
  timeoutMs?: number;
  fetchImpl?: typeof fetch;
}

export interface CallOptions {
  timeoutMs?: number;
}

export interface MailQuery {
  from?: string;
  to?: string;
  subject?: string;
  since?: string;
  unread?: boolean;
  limit?: number;
  fresh?: boolean;
}

export interface GetEmailQuery {
  id?: string;
  from?: string;
  to?: string;
  subject?: string;
  date?: string;
  fresh?: boolean;
}

export type JsonObject = Record<string, unknown>;

export class TodayAIMailError extends Error {
  detail: string;
  status: number | null;
  error: string | null;
  payload: unknown;
  constructor(
    detail: string,
    options?: { status?: number | null; error?: string | null; payload?: unknown }
  );
}

export class BadRequestError extends TodayAIMailError {}
export class AuthError extends TodayAIMailError {}
export class SessionExpiredError extends TodayAIMailError {}
export class ForbiddenError extends TodayAIMailError {}
export class NotFoundError extends TodayAIMailError {}
export class RateLimitedError extends TodayAIMailError {}
export class UpstreamError extends TodayAIMailError {}
export class ConnectionFailedError extends TodayAIMailError {}

export class TodayAIMail {
  constructor(options?: TodayAIMailOptions);
  baseUrl: string;
  apiKey: string | null;
  timeoutMs: number;
  health(options?: CallOptions): Promise<JsonObject>;
  session(options?: CallOptions): Promise<JsonObject>;
  settings(options?: CallOptions): Promise<JsonObject>;
  loginOtp(email: string, options?: CallOptions): Promise<JsonObject>;
  loginVerify(email: string, code: string, options?: CallOptions): Promise<JsonObject>;
  logout(options?: CallOptions): Promise<JsonObject>;
  accounts(options?: CallOptions): Promise<JsonObject>;
  gmailAccounts(
    query?: { accountId?: string; refresh?: boolean },
    options?: CallOptions
  ): Promise<JsonObject>;
  refreshAccount(accountId: string, options?: CallOptions): Promise<JsonObject>;
  removeAccount(accountId: string, options?: CallOptions): Promise<JsonObject>;
  connectGmail(accountId?: string, options?: CallOptions): Promise<JsonObject>;
  connectStatus(state: string, options?: CallOptions): Promise<JsonObject>;
  disconnectGmail(connectionId: string, options?: CallOptions): Promise<JsonObject>;
  listMail(query?: MailQuery, options?: CallOptions): Promise<JsonObject>;
  inbox(query?: MailQuery, options?: CallOptions): Promise<JsonObject>;
  latestOtp(query: MailQuery, options?: CallOptions): Promise<string | null>;
  getEmail(query?: GetEmailQuery, options?: CallOptions): Promise<JsonObject>;
  backup(password: string, options?: CallOptions): Promise<JsonObject>;
  restore(
    password: string,
    backup: JsonObject | string,
    options?: CallOptions
  ): Promise<JsonObject>;
  audit(limit?: number, options?: CallOptions): Promise<JsonObject>;
  logs(limit?: number, options?: CallOptions): Promise<JsonObject>;
  clearLogs(options?: CallOptions): Promise<JsonObject>;
  models(options?: CallOptions): Promise<JsonObject>;
  setModel(model: string, options?: CallOptions): Promise<JsonObject>;
}

export default TodayAIMail;
