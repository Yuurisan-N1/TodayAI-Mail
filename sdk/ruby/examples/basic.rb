# frozen_string_literal: true

require_relative "../lib/todayaimail"

mail = TodayAIMail::Client.new(
  base_url: ENV.fetch("TODAYAI_MAIL_URL", "http://127.0.0.1:8787"),
  api_key: ENV["TODAYAI_MAIL_API_KEY"]
)

code = mail.latest_otp(from: "security@example.com", to: "you@gmail.com")
puts code

inbox = mail.inbox(from: "security@example.com", to: "you@gmail.com",
                   limit: 5, fresh: true)
inbox["messages"].each do |message|
  puts [message["subject"], message["otp"], message["urls"]].inspect
end

puts mail.accounts.inspect
