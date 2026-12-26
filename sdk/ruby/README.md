# todayaimail for Ruby

Read your Gmail inbox and grab verification codes from Ruby, through a TodayAI Mail server you run yourself.

The Rust server stays the backend. It signs in to Today AI, holds the encrypted sessions, knows which Gmail belongs to which Today account, and reads mail through the owning account. This gem is the small client your own bot requires. It speaks the server API, attaches your api key, and hands back plain hashes exactly as the server sends them. It uses only the Ruby standard library, so no dependency is installed with it.

## Install

```bash
gem install todayaimail
```

You also need the server running. Grab it from the [TodayAI Mail repository](https://github.com/Yuurisan-N1/TodayAI-Mail), log in with your Today AI account, connect your Gmail in the panel, and set a password in `server.api_key` inside its config.

## Read a verification code

```ruby
require "todayaimail"

mail = TodayAIMail::Client.new(
  base_url: "http://127.0.0.1:8787",
  api_key: ENV["TODAYAI_MAIL_API_KEY"]
)

code = mail.latest_otp(from: "security@example.com", to: "you@gmail.com")
puts code
```

That is the whole flow. `latest_otp` asks for a fresh inbox read, so a cached reply cannot hide a code that just arrived, and returns the newest code or `nil` when the mail carries none. Codes may be digits or a mix of letters and digits. The server extracts them and checks them against the mail text before answering, so a code the model invents never reaches you. Keep the api key in an environment variable, never in code you share.

## Browse the inbox

```ruby
reply = mail.inbox(
  from: "security@example.com",
  to: "you@gmail.com",
  subject: "verify",
  unread: true,
  limit: 10,
  fresh: true
)

reply["messages"].each do |message|
  puts [message["subject"], message["otp"], message["urls"]].inspect
end
```

Every message carries `otp` and `urls` beside the usual subject, date, snippet and unread flag. Read one mail in full by the id from a listing, or by sender and subject:

```ruby
full = mail.get_email(from: "security@example.com", subject: "verify your account")
puts full["message"]["body_text"]
puts [full["message"]["otp"], full["message"]["urls"]].inspect
```

## Accounts

```ruby
puts mail.health.inspect
puts mail.accounts.inspect
puts mail.gmail_accounts["gmail_accounts"].inspect
```

Accounts come from the server map, so listing them costs no call to Today. One Today account holds up to five Gmail accounts, and the server routes each read to the account that owns the recipient. Log a Today account in, refresh one account by hand, connect another Gmail into a chosen account, or disconnect one by its connection id:

```ruby
mail.login_otp("you@example.com")
mail.login_verify("you@example.com", "the code from your email")

mail.refresh_account("today-1")

started = mail.connect_gmail("today-1")
puts started["authorization_url"]
puts mail.connect_status(started["state"]).inspect

mail.disconnect_gmail("the connectionId from gmail_accounts")
mail.remove_account("today-2")
```

Open the authorization url in a browser to approve the Gmail, then poll the status until `done` turns true. A full account is refused with a clear error before anything starts.

## Backup, audit and model

```ruby
require "json"

saved = mail.backup("a long backup password")
File.write(saved["filename"], JSON.generate(saved["backup"]))

puts mail.audit(20).inspect
puts mail.models.inspect
mail.set_model("qwen3.8-flash")
```

Restore takes the same password and the envelope hash from that file. A wrong password changes nothing on the server.

```ruby
envelope = JSON.parse(File.read("todayai-mail-backup.json"))
mail.restore("a long backup password", envelope)
```

## Errors you can act on

Every failure raises a typed error carrying the server status, its error label and its detail sentence:

```ruby
begin
  code = mail.latest_otp(from: "security@example.com", to: "you@gmail.com")
  puts code
rescue TodayAIMail::SessionExpiredError => e
  puts "log that Today account in again: #{e.detail}"
rescue TodayAIMail::RateLimitedError
  puts "slow down, the per minute mail limit was hit"
end
```

`AuthError` means the api key header was missing or wrong. `ForbiddenError` means a readonly key reached a route it cannot use, which is exactly the key to hand a bot that only reads mail. `NotFoundError` names an account, connection or message that does not exist. `SessionExpiredError` names the Today account whose session Today rejected, and logging that account in again clears it. The timeout is yours to set, in the constructor or on any single call:

```ruby
mail = TodayAIMail::Client.new(
  base_url: "http://127.0.0.1:8787",
  api_key: ENV["TODAYAI_MAIL_API_KEY"],
  timeout: 180
)
```

## What this gem is not

It holds no Today session, reads no Gmail by itself, and stores nothing. Stop the Rust server and this client has nothing to talk to. That split is deliberate: the backend with your sessions stays on your machine, and this thin client is safe to require anywhere your bot runs.

The full route reference lives in the repository docs, and the running server serves the same spec at its docs page. This gem is published under the same license as the server.
