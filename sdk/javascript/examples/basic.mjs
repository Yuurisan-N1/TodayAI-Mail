import { TodayAIMail } from "../src/index.js";

const mail = new TodayAIMail({
  baseUrl: process.env.TODAYAI_MAIL_URL || "http://127.0.0.1:8787",
  apiKey: process.env.TODAYAI_MAIL_API_KEY,
});

const code = await mail.latestOtp({
  from: "security@example.com",
  to: "you@gmail.com",
});
console.log(code);

const inbox = await mail.inbox({
  from: "security@example.com",
  to: "you@gmail.com",
  limit: 5,
  fresh: true,
});
for (const message of inbox.messages) {
  console.log(message.subject, message.otp, message.urls);
}

console.log(await mail.accounts());
