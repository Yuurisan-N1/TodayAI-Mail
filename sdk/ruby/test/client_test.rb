# frozen_string_literal: true

require "json"
require "minitest/autorun"
require "socket"

require_relative "../lib/todayaimail"

# A tiny mock of the TodayAI Mail server, enough to prove the client
# sends the api key header, shapes each body the way the real routes
# expect, and turns failure replies into the typed errors.
class MockServer
  attr_reader :seen, :port

  def initialize
    @seen = []
    @server = TCPServer.new("127.0.0.1", 0)
    @port = @server.addr[1]
    @thread = Thread.new { serve }
  end

  def stop
    @server.close
    @thread.kill
  end

  private

  def serve
    loop do
      socket = @server.accept
      handle(socket)
    end
  rescue IOError, Errno::EBADF
    nil
  end

  def handle(socket)
    request_line = socket.gets
    return socket.close unless request_line

    method, path = request_line.split(" ")[0, 2]
    headers = {}
    while (line = socket.gets) && line != "\r\n"
      key, value = line.split(": ", 2)
      headers[key.downcase] = value.strip
    end
    length = headers["content-length"].to_i
    raw = length.positive? ? socket.read(length) : ""
    body = raw.nil? || raw.empty? ? nil : JSON.parse(raw)
    @seen << { method: method, path: path, key: headers["x-api-key"], body: body }

    status, payload = route(path, headers)
    text = JSON.generate(payload)
    socket.write "HTTP/1.1 #{status} OK\r\nContent-Type: application/json\r\n" \
                 "Content-Length: #{text.bytesize}\r\nConnection: close\r\n\r\n#{text}"
    socket.close
  end

  def route(path, headers)
    return [200, { "ok" => true, "connected" => true }] if path == "/healthz"
    if headers["x-api-key"] == "wrong"
      return [401, { "ok" => false, "error" => "unauthorized", "detail" => "bad api key" }]
    end
    if headers["x-api-key"] == "readonly" && path.start_with?("/api/backup")
      return [403, { "ok" => false, "error" => "forbidden", "detail" => "readonly key" }]
    end

    case path
    when "/api/session" then [200, { "ok" => true, "accounts" => 1 }]
    when "/api/accounts" then [200, { "ok" => true, "accounts" => [{ "id" => "today-1" }] }]
    when "/api/mail/direct/accounts"
      [200, { "ok" => true, "gmail_accounts" => [{ "email" => "you@gmail.com" }] }]
    when "/api/mail/inbox"
      [200, { "ok" => true, "messages" => [
        { "subject" => "Your code", "otp" => "AB12CD", "urls" => ["https://example.com/verify"] },
        { "subject" => "Older", "otp" => nil, "urls" => [] }
      ] }]
    when "/api/mail/get"
      [200, { "ok" => true,
              "message" => { "body_text" => "code AB12CD", "otp" => "AB12CD", "urls" => [] } }]
    when "/api/login/otp" then [200, { "ok" => true, "sent" => true }]
    when "/api/login/verify" then [200, { "ok" => true, "account_id" => "today-1" }]
    when "/api/backup"
      [200, { "ok" => true, "filename" => "backup.json", "backup" => { "sealed" => true } }]
    when "/api/restore" then [200, { "ok" => true, "restored" => 1 }]
    when "/api/audit?limit=5" then [200, { "ok" => true, "entries" => [] }]
    when "/api/mail/list"
      [429, { "ok" => false, "error" => "rate_limited", "detail" => "slow down" }]
    when "/api/accounts/remove"
      [404, { "ok" => false, "error" => "not_found", "detail" => "no such account" }]
    when "/api/accounts/refresh"
      [502, { "ok" => false, "error" => "session_expired", "detail" => "log in again" }]
    else [200, { "ok" => true }]
    end
  end
end

class ClientTest < Minitest::Test
  def setup
    @mock = MockServer.new
    @base_url = "http://127.0.0.1:#{@mock.port}"
  end

  def teardown
    @mock.stop
  end

  def client(api_key = "full-key")
    TodayAIMail::Client.new(base_url: @base_url, api_key: api_key)
  end

  def test_health_sends_no_api_key_and_api_routes_send_it
    mail = client
    assert_equal true, mail.health["connected"]
    assert_nil @mock.seen.last[:key]
    mail.session
    assert_equal "full-key", @mock.seen.last[:key]
  end

  def test_accounts_and_gmail_accounts
    mail = client
    assert_equal "today-1", mail.accounts["accounts"][0]["id"]
    gmail = mail.gmail_accounts(account_id: "today-1", refresh: true)
    assert_equal "you@gmail.com", gmail["gmail_accounts"][0]["email"]
    assert_equal({ "account_id" => "today-1", "refresh" => true }, @mock.seen.last[:body])
  end

  def test_inbox_carries_otp_and_urls_and_latest_otp_picks_the_newest_code
    mail = client
    inbox = mail.inbox(from: "security@example.com", to: "you@gmail.com", limit: 10)
    assert_equal "AB12CD", inbox["messages"][0]["otp"]
    assert_equal ["https://example.com/verify"], inbox["messages"][0]["urls"]
    code = mail.latest_otp(from: "security@example.com", to: "you@gmail.com")
    assert_equal "AB12CD", code
    assert_equal true, @mock.seen.last[:body]["fresh"]
  end

  def test_get_email_reads_one_full_message
    full = client.get_email(from: "security@example.com", subject: "Your code")
    assert_equal "AB12CD", full["message"]["otp"]
  end

  def test_login_backup_restore_and_audit
    mail = client
    assert_equal true, mail.login_otp("you@example.com")["sent"]
    assert_equal "today-1", mail.login_verify("you@example.com", "123456")["account_id"]
    saved = mail.backup("a long backup password")
    assert_equal "backup.json", saved["filename"]
    assert_equal 1, mail.restore("a long backup password", saved["backup"])["restored"]
    assert_equal [], mail.audit(5)["entries"]
  end

  def test_typed_errors_for_401_403_404_429_and_expired_sessions
    assert_raises(TodayAIMail::AuthError) { client("wrong").accounts }
    assert_raises(TodayAIMail::ForbiddenError) { client("readonly").backup("pw") }
    assert_raises(TodayAIMail::NotFoundError) { client.remove_account("today-9") }
    assert_raises(TodayAIMail::RateLimitedError) { client.list_mail(to: "you@gmail.com") }
    assert_raises(TodayAIMail::SessionExpiredError) { client.refresh_account("today-1") }
  end

  def test_a_bad_base_url_is_refused_before_any_call
    assert_raises(ArgumentError) do
      TodayAIMail::Client.new(base_url: "ftp://example.com")
    end
  end
end
