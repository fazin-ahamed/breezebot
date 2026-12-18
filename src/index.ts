import { App } from '@slack/bolt';
import { config } from 'dotenv';
import { VercelReceiver } from '@vercel/slack-bolt';

config();

const receiver = new VercelReceiver()

const app = new App({
  token: process.env.SLACK_BOT_TOKEN!,
  signingSecret: process.env.SLACK_SIGNING_SECRET!,
  receiver,
  deferInitialization: true
});

app.event("member_joined_channel", async ({event, say}) => {
  if (event.channel === process.env.CHANNEL_ID) {
    await say(`<@${event.user}>, Welcome to the channel!!! :yayayayayay: :ultrafastparrot:`)
  }
});

app.message(":ultrafastparrot:", async ({ message, say }) => {
  if (
    message.subtype === undefined ||
    message.subtype === "bot_message"
  ) {
    await say(`I'm super duper fast!!! :hyperfastparrot:`)
  };
});

app.message("super sus", async ({ message, say, client}) => {
  if (
    message.subtype === undefined ||
    message.subtype === "bot_message"
  ) {
    await client.reactions.add({
      channel: message.channel,
      timestamp: message.ts,
      name: "susge"
    })
  };
});

export default { fetch: receiver.fetch };
