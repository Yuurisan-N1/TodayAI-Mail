# frozen_string_literal: true

# A thin client for a running TodayAI Mail server.
#
# The Rust server stays the backend. It owns the Today AI sessions, the
# account map and every mail read. This client only speaks its HTTP API
# with the api key header attached and returns the JSON replies as plain
# hashes, exactly as the server sends them. It uses only the Ruby
# standard library, so no dependency is installed with it.

require "json"
require "net/http"
require "uri"

module TodayAIMail
  VERSION = "0.1.0"

  # Base class for every failure this client raises. It carries the
  # server status, its error label and the raw payload beside the
  # detail sentence, so a caller can act on the kind of failure
  # without parsing message text.
  class Error < StandardError
    attr_reader :detail, :status, :error, :payload

    def initialize(detail, status: nil, error: nil, payload: nil)
      @detail = detail
      @status = status
      @error = error
      @payload = payload
      super(detail)
    end

    def to_s
      parts = []
      parts << status.to_s unless status.nil?
      parts << error if error
      parts << detail
      parts.join(": ")
    end
  end

  class BadRequestError < Error; end
  class AuthError < Error; end
  class SessionExpiredError < Error; end
  class ForbiddenError < Error; end
  class NotFoundError < Error; end
  class RateLimitedError < Error; end
  class UpstreamError < Error; end
  class ConnectionFailedError < Error; end

  def self.error_from_response(status, payload)
    error = nil
    detail = "request failed"
    if payload.is_a?(Hash)
      error = payload["error"]
      detail = payload["detail"] || payload["message"] || detail
    elsif payload
      detail = payload.to_s
    end
    options = { status: status, error: error, payload: payload }
    return SessionExpiredError.new(detail, **options) if error == "session_expired"

    klass = case status
            when 400 then BadRequestError
            when 401 then AuthError
            when 403 then ForbiddenError
            when 404 then NotFoundError
            when 429 then RateLimitedError
            when 500..599 then UpstreamError
            else Error
            end
    klass.new(detail, **options)
  end

  # Client for one TodayAI Mail server.
  #
  # base_url is where the Rust server listens, for example
  # http://127.0.0.1:8787 or a tunnel link. api_key is the
  # server.api_key value from its config, or the readonly key for a
  # bot that only reads mail. timeout defaults to two minutes and can
  # be overridden per call. Mail reads wait on a Today AI chat turn,
  # so keep the timeout generous.
  class Client
    attr_reader :base_url, :timeout

    def initialize(base_url: "http://127.0.0.1:8787", api_key: nil, timeout: 120)
      uri = begin
        URI.parse(base_url)
      rescue URI::InvalidURIError
        nil
      end
      unless uri && %w[http https].include?(uri.scheme) && uri.host
        raise ArgumentError, "base_url must be an http or https url"
      end

      @base_url = base_url.sub(%r{/+\z}, "")
      @api_key = api_key
      @timeout = timeout
    end

    def request(method, path, body: nil, query: nil, timeout: nil)
      uri = URI.parse(@base_url + path)
      if query
        pairs = clean(query).map { |key, value| [key.to_s, value.to_s] }
        uri.query = URI.encode_www_form(pairs) unless pairs.empty?
      end

      http_request = build_request(method, uri)
      http_request["Accept"] = "application/json"
      http_request["X-API-Key"] = @api_key if @api_key && path.start_with?("/api/")
      unless body.nil?
        http_request["Content-Type"] = "application/json"
        http_request.body = JSON.generate(body)
      end

      limit = timeout.nil? ? @timeout : timeout
      response = begin
        Net::HTTP.start(uri.host, uri.port, use_ssl: uri.scheme == "https",
                        open_timeout: limit, read_timeout: limit) do |http|
          http.request(http_request)
        end
      rescue StandardError => e
        raise ConnectionFailedError,
              "could not reach the TodayAI Mail server at #{@base_url}: #{e.message}"
      end

      raw = response.body.to_s
      payload = nil
      unless raw.empty?
        begin
          payload = JSON.parse(raw)
        rescue JSON::ParserError
          raise Error.new("the server answered with a body that is not JSON",
                          status: response.code.to_i, payload: raw[0, 200])
        end
      end

      status = response.code.to_i
      if status >= 400 || (payload.is_a?(Hash) && payload["ok"] == false)
        raise TodayAIMail.error_from_response(status, payload)
      end
      unless payload.is_a?(Hash)
        raise Error.new("the server answered with an unexpected JSON shape",
                        status: status, payload: payload)
      end

      payload
    end

    # Health and session

    def health(timeout: nil)
      request("GET", "/healthz", timeout: timeout)
    end

    def session(timeout: nil)
      request("GET", "/api/session", timeout: timeout)
    end

    def settings(timeout: nil)
      request("GET", "/api/settings", timeout: timeout)
    end

    def login_otp(email, timeout: nil)
      request("POST", "/api/login/otp", body: { "email" => email }, timeout: timeout)
    end

    def login_verify(email, code, timeout: nil)
      request("POST", "/api/login/verify",
              body: { "email" => email, "code" => code }, timeout: timeout)
    end

    def logout(timeout: nil)
      request("POST", "/api/logout", body: {}, timeout: timeout)
    end

    # Accounts

    def accounts(timeout: nil)
      request("GET", "/api/accounts", timeout: timeout)
    end

    def gmail_accounts(account_id: nil, refresh: false, timeout: nil)
      body = clean("account_id" => account_id)
      body["refresh"] = true if refresh
      request("POST", "/api/mail/direct/accounts", body: body, timeout: timeout)
    end

    def refresh_account(account_id, timeout: nil)
      request("POST", "/api/accounts/refresh",
              body: { "account_id" => account_id }, timeout: timeout)
    end

    def remove_account(account_id, timeout: nil)
      request("POST", "/api/accounts/remove",
              body: { "account_id" => account_id }, timeout: timeout)
    end

    def connect_gmail(account_id = nil, timeout: nil)
      request("POST", "/api/mail/direct/connect",
              body: clean("account_id" => account_id), timeout: timeout)
    end

    def connect_status(state, timeout: nil)
      request("POST", "/api/mail/direct/connect/status",
              body: { "state" => state }, timeout: timeout)
    end

    def disconnect_gmail(connection_id, timeout: nil)
      request("POST", "/api/mail/direct/disconnect",
              body: { "connectionId" => connection_id }, timeout: timeout)
    end

    # Mail

    def list_mail(from: nil, to: nil, subject: nil, since: nil, unread: nil,
                  limit: nil, fresh: false, timeout: nil)
      request("POST", "/api/mail/list",
              body: mail_query(from: from, to: to, subject: subject, since: since,
                               unread: unread, limit: limit, fresh: fresh),
              timeout: timeout)
    end

    def inbox(from: nil, to: nil, subject: nil, since: nil, unread: nil,
              limit: nil, fresh: false, timeout: nil)
      request("POST", "/api/mail/inbox",
              body: mail_query(from: from, to: to, subject: subject, since: since,
                               unread: unread, limit: limit, fresh: fresh),
              timeout: timeout)
    end

    # The newest verification code in the inbox, or nil when the mail
    # carries none. The read is fresh by default, so a cached reply
    # cannot hide a code that just arrived.
    def latest_otp(from: nil, to: nil, subject: nil, since: nil, unread: nil,
                   limit: 10, fresh: true, timeout: nil)
      reply = inbox(from: from, to: to, subject: subject, since: since,
                    unread: unread, limit: limit, fresh: fresh, timeout: timeout)
      (reply["messages"] || []).each do |message|
        return message["otp"] if message["otp"]
      end
      nil
    end

    def get_email(id: nil, from: nil, to: nil, subject: nil, date: nil,
                  fresh: false, timeout: nil)
      body = clean("id" => id, "from" => from, "to" => to,
                   "subject" => subject, "date" => date)
      body["fresh"] = true if fresh
      request("POST", "/api/mail/get", body: body, timeout: timeout)
    end

    # Backup, audit, model, logs

    def backup(password, timeout: nil)
      request("POST", "/api/backup", body: { "password" => password }, timeout: timeout)
    end

    def restore(password, backup, timeout: nil)
      request("POST", "/api/restore",
              body: { "password" => password, "backup" => backup }, timeout: timeout)
    end

    def audit(limit = 200, timeout: nil)
      request("GET", "/api/audit", query: { "limit" => limit }, timeout: timeout)
    end

    def logs(limit = 200, timeout: nil)
      request("GET", "/api/logs", query: { "limit" => limit }, timeout: timeout)
    end

    def clear_logs(timeout: nil)
      request("DELETE", "/api/logs", timeout: timeout)
    end

    def models(timeout: nil)
      request("GET", "/api/models", timeout: timeout)
    end

    def set_model(model, timeout: nil)
      request("POST", "/api/model", body: { "model" => model }, timeout: timeout)
    end

    private

    def clean(hash)
      hash.reject { |_key, value| value.nil? }
    end

    def mail_query(from:, to:, subject:, since:, unread:, limit:, fresh:)
      body = clean("from" => from, "to" => to, "subject" => subject,
                   "since" => since, "unread" => unread, "limit" => limit)
      body["fresh"] = true if fresh
      body
    end

    def build_request(method, uri)
      klass = {
        "GET" => Net::HTTP::Get,
        "POST" => Net::HTTP::Post,
        "DELETE" => Net::HTTP::Delete
      }.fetch(method)
      klass.new(uri)
    end
  end
end
