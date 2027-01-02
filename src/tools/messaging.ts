// Messages in someone's name: previewed privately, sent only on their click,
// always marked "via Breezy".
import { z } from "zod";
import { channelInfo, isMember } from "../core/access";
import { propose } from "../core/confirm";
import { consent, member } from "../core/people";
import type { App } from "../core/turn";
import { DAY, now } from "../store";
import { cut } from "../slack/text";
import type { Def } from "./common";

const userOf = (raw: string) => raw.match(/[UW][A-Z0-9]{6,}/)?.[0];

export const relayMuted = (app: App, user: string) => app.store.get(`relay:off:${user}`) === true;
export function setRelay(app: App, user: string, allow: boolean) {
  if (allow) app.store.del(`relay:off:${user}`); else app.store.put(`relay:off:${user}`, true);
}

async function checkPair(app: App, from: string, to: string) {
  const [sender, target] = [await member(app, from), await member(app, to)];
  if (target.isBot || target.deleted || target.external) throw new Error("i can't DM that account");
  if (sender.deleted || sender.external || sender.isBot) throw new Error("you can't send through me");
  if (relayMuted(app, to)) throw new Error("they turned off DMs through me");
  if (consent(app, to) === "denied") throw new Error("they opted out of breezy");
  return { sender, target };
}

function countKey(scope: string) { return `relay:count:${scope}:${Math.floor(now() / DAY)}`; }
function take(app: App, scope: string, max: number) {
  const n = app.store.get<number>(countKey(scope)) ?? 0;
  if (n >= max) throw new Error("daily DM limit reached");
  app.store.put(countKey(scope), n + 1, 2 * DAY);
}

export async function sendRelay(app: App, from: string, p: { to: string; text: string }): Promise<string> {
  const { sender, target } = await checkPair(app, from, p.to);
  app.store.tx(() => { take(app, `pair:${from}:${p.to}`, 3); take(app, `from:${from}`, 12); take(app, `to:${p.to}`, 12); });
  const { channel } = await app.slack.call("conversations.open", { users: p.to });
  await app.slack.call("chat.postMessage", {
    channel: channel.id,
    text: `message from ${sender.name} (<@${from}>) via Breezy:\n>${p.text.replace(/\n/g, "\n>")}\n_reply to them directly; I don't forward replies. DM me "stop relay DMs" to block these._`,
    unfurl_links: false,
  });
  app.store.audit(from, "relay_dm", p.to);
  return `sent to ${target.name}.`;
}

export async function sendAsOwner(app: App, user: string, p: { channel: string; text: string; thread?: string }): Promise<string> {
  if (user !== app.config.ownerId) throw new Error("owner only");
  const info = await channelInfo(app, p.channel);
  if (info.isPrivate || info.isShared || !info.isMember) throw new Error("only joined public channels");
  const me = await member(app, user);
  await app.slack.call("chat.postMessage", { channel: p.channel, thread_ts: p.thread, text: p.text, username: `${me.name} via Breezy` });
  app.store.audit(user, "post_as_owner", p.channel);
  return `posted in #${info.name}.`;
}

export async function sendPost(app: App, user: string, p: { channel: string; text: string; thread?: string }): Promise<string> {
  const info = await channelInfo(app, p.channel);
  if (info.isPrivate || info.isShared || !info.isMember) throw new Error("only public channels i'm in");
  if (!(await isMember(app, p.channel, user))) throw new Error("join that channel first");
  await app.slack.call("chat.postMessage", { channel: p.channel, thread_ts: p.thread, text: `${p.text}\n_asked by <@${user}>_`, unfurl_links: false });
  app.store.audit(user, "post", p.channel);
  return `posted in #${info.name}.`;
}

export const messagingTools: Def[] = [
  {
    name: "post_message", group: "messaging",
    description: "Draft a message from Breezy into a public channel or thread the requester is in, marked with who asked. Needs their click.",
    input: z.object({ channel: z.string(), text: z.string().min(1).max(3000), thread_ts: z.string().optional() }),
    run: async (a, ctx) => {
      const channel = a.channel.match(/[CG][A-Z0-9]{6,}/)?.[0];
      if (!channel) return { error: "tag the channel" };
      const info = await channelInfo(ctx.app, channel);
      if (info.isPrivate) return { error: "only public channels" };
      propose(ctx.app, ctx.turn, "post", { channel, text: a.text, thread: a.thread_ts }, `post in #${info.name} (marked as asked by you):\n>${cut(a.text, 2500).replace(/\n/g, "\n>")}`, "Post");
      return { waiting: "they have a Post button" };
    },
  },
  {
    name: "dm_for_me", group: "messaging",
    description: "Draft a DM to a member from the requester, delivered through Breezy. They get a private preview with a Send button. Use their exact words unless asked to rewrite. Nothing sends until they click.",
    input: z.object({ user: z.string().describe("recipient mention or ID"), text: z.string().min(1).max(3000) }),
    run: async (a, ctx) => {
      const to = userOf(a.user);
      if (!to) return { error: "tag the person so i get the exact account" };
      if (to === ctx.app.botId) return { error: "that's me" };
      const { target } = await checkPair(ctx.app, ctx.turn.user, to);
      propose(ctx.app, ctx.turn, "relay_dm", { to, text: a.text }, `DM to *${target.name}* (<@${to}>), from you, via Breezy:\n>${cut(a.text, 2500).replace(/\n/g, "\n>")}`, "Send DM");
      return { waiting: "they see a private preview with Send. don't say it was sent." };
    },
  },
  {
    name: "post_as_me", group: "messaging", owner: true,
    description: "Draft a channel post under the owner's name (marked via Breezy). Needs their click.",
    input: z.object({ channel: z.string(), text: z.string().min(1).max(3000), thread_ts: z.string().optional() }),
    run: async (a, ctx) => {
      const channel = a.channel.match(/[CG][A-Z0-9]{6,}/)?.[0];
      if (!channel) return { error: "tag the channel" };
      const info = await channelInfo(ctx.app, channel);
      if (info.isPrivate) return { error: "only public channels" };
      propose(ctx.app, ctx.turn, "post_as", { channel, text: a.text, thread: a.thread_ts }, `post in #${info.name} as you:\n>${cut(a.text, 2500).replace(/\n/g, "\n>")}`, "Post");
      return { waiting: "they have a Post button" };
    },
  },
];
