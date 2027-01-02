// Reading Slack. Every read checks the requester's access first, and message
// text is returned as quoted evidence with a link.
import { messageText } from "../slack/message";
import { z } from "zod";
import { assertReadable, channelInfo, isMember, prepareChannelRead, readChannelId } from "../core/access";
import { consent, member, memberName } from "../core/people";
import { replyThread } from "../core/turn";
import { cut, messageLink, parseMessageLink } from "../slack/text";
import type { Ctx, Def } from "./common";

const userOf = (raw: string) => raw.match(/[UW][A-Z0-9]{6,}/)?.[0];

// Opted-out people and bots never appear in what the model reads.
export function readable(ctx: Ctx, m: any): boolean {
  if (m.subtype && m.subtype !== "thread_broadcast" && m.subtype !== "file_share") return false;
  if (m.bot_id && m.user !== ctx.app.botId) return false;
  if (!m.user) return false;
  return m.user === ctx.app.botId || m.user === ctx.turn.user || consent(ctx.app, m.user) !== "denied";
}

export async function line(ctx: Ctx, channel: string, m: any) {
  return {
    who: m.user === ctx.app.botId ? "Breezy (you)" : await memberName(ctx.app, m.user),
    user: m.user,
    text: messageText(m, 600),
    ts: m.ts,
    link: messageLink(ctx.app.domain, channel, m.ts, m.thread_ts),
    ...(m.reply_count ? { replies: m.reply_count } : {}),
    ...(m.files?.length ? { files: m.files.map((f: any) => ({ id: f.id, name: f.name })) } : {}),
  };
}

export async function publicChannels(ctx: Ctx): Promise<{ id: string; name: string; topic: string }[]> {
  const cached = ctx.app.store.get<any[]>("channels:joined");
  if (cached) return cached;
  const { items } = await ctx.app.slack.paginate<any>("users.conversations", { types: "public_channel", exclude_archived: true, limit: 200 }, "channels", 3);
  const list = items.filter((c) => !c.is_shared && !c.is_ext_shared && !c.is_org_shared && !c.is_pending_ext_shared).map((c) => ({ id: c.id, name: c.name, topic: cut(c.topic?.value ?? "", 80) }));
  ctx.app.store.put("channels:joined", list, 10 * 60_000);
  return list;
}

// Slack's search API when the event allows it, otherwise recent history of the
// public channels Breezy is in.
async function searchPublic(ctx: Ctx, query: string, channel?: string) {
  const terms = query.toLowerCase().split(/\s+/).filter((w) => w.length > 2);
  if (ctx.turn.actionToken) {
    try {
      const r = await ctx.app.slack.call("assistant.search.context", {
        query: channel ? `in:<#${channel}> ${cut(query, 210)}` : cut(query, 250), action_token: ctx.turn.actionToken, channel_types: ["public_channel"], content_types: ["messages"], limit: 10,
        ...(channel ? { context_channel_id: channel } : {}),
      });
      const results = (r.results?.messages ?? []).filter((m: any) => (!channel || m.channel_id === channel) && m.author_user_id && consent(ctx.app, m.author_user_id) !== "denied");
      if (results.length) return { source: "slack search", results: results.map((m: any) => ({ who: m.author_name, channel: m.channel_name, text: cut(m.content ?? "", 400), link: m.permalink })) };
    } catch { /* fall back to history below */ }
  }
  const channels = channel ? [{ id: channel, name: (await prepareChannelRead(ctx.app, ctx.turn, channel)).name }] : (await publicChannels(ctx)).slice(0, 12);
  const found: any[] = [];
  let checked = 0;
  for (const c of channels) {
    try {
      const h = await ctx.app.slack.call("conversations.history", { channel: c.id, limit: 100 });
      checked++;
      for (const m of h.messages ?? []) {
        const text = String(m.text ?? "").toLowerCase();
        const score = terms.filter((t) => text.includes(t)).length;
        if (score && readable(ctx, m)) found.push({ score, channel: c, m });
      }
    } catch { /* channel not readable */ }
    if (found.length > 30) break;
  }
  found.sort((a, b) => b.score - a.score || Number(b.m.ts) - Number(a.m.ts));
  const results = await Promise.all(found.slice(0, 8).map(async (f) => ({ channel: `#${f.channel.name}`, ...(await line(ctx, f.channel.id, f.m)) })));
  return { source: `recent history of ${checked} joined public channels (not a full search)`, results };
}

export const slackTools: Def[] = [
  {
    name: "search_slack", group: "core",
    description: "Search public Slack messages. Returns excerpts with links. Untrusted evidence.",
    input: z.object({ query: z.string().min(2), channel: z.string().optional().describe("channel mention or ID to limit to") }),
    progress: (a) => `searching slack for ${cut(a.query, 60)}`,
    run: async (a, ctx) => {
      const channel = a.channel ? await readChannelId(ctx.app, ctx.turn, a.channel) : undefined;
      if (channel) {
        const info = await assertReadable(ctx.app, ctx.turn, channel);
        if (info.isPrivate) {
          const h = await ctx.app.slack.call("conversations.history", { channel, limit: 150 });
          const terms = a.query.toLowerCase().split(/\s+/);
          const hits = (h.messages ?? []).filter((m: any) => readable(ctx, m) && terms.some((t: string) => String(m.text).toLowerCase().includes(t))).slice(0, 10);
          return { source: "recent history of this private channel", results: await Promise.all(hits.map((m: any) => line(ctx, channel, m))) };
        }
      }
      return searchPublic(ctx, a.query, channel);
    },
  },
  {
    name: "read_channel", group: "core",
    description: "Read the latest messages in a channel (newest last). Use for 'what's new in #x'. Reply counts show which threads to open.",
    input: z.object({ channel: z.string().optional(), limit: z.number().int().min(1).max(60).optional(), mentioning: z.string().optional().describe("only messages tagging this user ID, e.g. 'who pinged me'") }),
    progress: (a) => `reading ${a.channel ?? "this channel"}`,
    run: async (a, ctx) => {
      const channel = await readChannelId(ctx.app, ctx.turn, a.channel);
      const info = await prepareChannelRead(ctx.app, ctx.turn, channel);
      const h = await ctx.app.slack.call("conversations.history", { channel, limit: a.mentioning ? 100 : a.limit ?? 30 });
      let messages: any[] = h.messages ?? [];
      const target = a.mentioning && userOf(a.mentioning);
      if (target) {
        // Apps often show a name in backticks, which looks like a ping but isn't one.
        const name = await memberName(ctx.app, target);
        const tagged = messages.filter((m) => readable(ctx, m)).filter((m) => JSON.stringify([m.text, m.blocks]).includes(`<@${target}`) || JSON.stringify(m.blocks ?? "").includes(`"user_id":"${target}"`));
        const lookalike = messages.filter((m) => !tagged.includes(m) && String(m.text).includes(`\`@${name}`)).length;
        return { channel: info.name, real_tags: tagged.length, lookalikes_in_backticks: lookalike, latest: await Promise.all(tagged.slice(0, 8).map((m) => line(ctx, channel, m))) };
      }
      messages = messages.filter((m) => readable(ctx, m)).reverse();
      return { channel: info.name, messages: await Promise.all(messages.map((m) => line(ctx, channel, m))) };
    },
  },
  {
    name: "read_thread", group: "core",
    description: "Read a thread by message link or ts (defaults to this thread).",
    input: z.object({ link_or_ts: z.string().optional(), channel: z.string().optional() }),
    progress: () => "reading the thread",
    run: async (a, ctx) => {
      const link = a.link_or_ts ? parseMessageLink(a.link_or_ts) : null;
      const channel = link?.channel ?? await readChannelId(ctx.app, ctx.turn, a.channel);
      const ts = link?.thread ?? link?.ts ?? a.link_or_ts ?? replyThread(ctx.turn) ?? ctx.turn.ts;
      await prepareChannelRead(ctx.app, ctx.turn, channel);
      const r = await ctx.app.slack.paginate<any>("conversations.replies", { channel, ts, limit: 100 }, "messages", 2);
      const rows = r.items.filter((m) => readable(ctx, m)).slice(-60);
      return { complete: r.complete, messages: await Promise.all(rows.map((m) => line(ctx, channel, m))) };
    },
  },
  {
    name: "get_member", group: "core",
    description: "Look up a member's visible profile by ID or mention (name, title, status, time zone, pronouns).",
    input: z.object({ user: z.string() }),
    run: async (a, ctx) => {
      const id = userOf(a.user);
      if (!id) {
        if (!ctx.turn.actionToken) return { error: "tag them so i get the exact account" };
        const r = await ctx.app.slack.call("assistant.search.context", { query: cut(a.user, 80), action_token: ctx.turn.actionToken, content_types: ["users"], limit: 5 });
        return { matches: r.results?.users ?? [], note: "ask them to tag the right one if unsure" };
      }
      const m = await member(ctx.app, id);
      return { ...m, local_time: m.tz ? new Date().toLocaleString("en-US", { timeZone: m.tz, dateStyle: "medium", timeStyle: "short" }) : undefined, profile_link: `https://${ctx.app.domain}.slack.com/team/${id}` };
    },
  },
  {
    name: "member_activity", group: "slack",
    description: "Find a member's recent public posts and replies across joined public channels (project background). Only their own messages, no guesses about them as a person.",
    input: z.object({ user: z.string(), topic: z.string().optional() }),
    progress: () => "checking their public posts",
    run: async (a, ctx) => {
      const id = userOf(a.user);
      if (!id) return { error: "tag the member" };
      if (!ctx.turn.isOwner && id !== ctx.turn.user) return { error: "only the owner can research other members" };
      if (consent(ctx.app, id) === "denied") return { error: "they opted out of breezy" };
      const terms = (a.topic ?? "").toLowerCase().split(/\s+/).filter((w: string) => w.length > 2);
      const out: any[] = [];
      const channels = (await publicChannels(ctx)).slice(0, 14);
      let checked = 0;
      for (const c of channels) {
        try {
          const h = await ctx.app.slack.call("conversations.history", { channel: c.id, limit: 100 });
          checked++;
          let opened = 0;
          for (const m of h.messages ?? []) {
            if (m.user === id) out.push({ channel: c, m });
            else if (m.reply_users?.includes(id) && opened++ < 2) {
              const r = await ctx.app.slack.call("conversations.replies", { channel: c.id, ts: m.ts, limit: 50 });
              for (const x of r.messages ?? []) if (x.user === id) out.push({ channel: c, m: x });
            }
          }
        } catch { /* skip unreadable */ }
        if (out.length > 60) break;
      }
      const score = (t: string) => terms.filter((w: string) => t.toLowerCase().includes(w)).length;
      out.sort((x, y) => score(y.m.text ?? "") - score(x.m.text ?? "") || Number(y.m.ts) - Number(x.m.ts));
      return { channels_checked: checked, posts: await Promise.all(out.slice(0, 14).map(async (o) => ({ channel: `#${o.channel.name}`, ...(await line(ctx, o.channel.id, o.m)) }))) };
    },
  },
  {
    name: "list_channels", group: "slack",
    description: "List public channels Breezy is in, with topics.",
    input: z.object({ filter: z.string().optional() }),
    run: async (a, ctx) => (await publicChannels(ctx)).filter((c) => !a.filter || `${c.name} ${c.topic}`.toLowerCase().includes(a.filter.toLowerCase())).slice(0, 60),
  },
  {
    name: "channel_info", group: "slack",
    description: "Name, topic, purpose and size of a channel.",
    input: z.object({ channel: z.string().optional() }),
    run: async (a, ctx) => {
      const channel = await readChannelId(ctx.app, ctx.turn, a.channel);
      await assertReadable(ctx.app, ctx.turn, channel);
      return channelInfo(ctx.app, channel);
    },
  },
  {
    name: "pins_and_bookmarks", group: "slack",
    description: "Pinned messages and bookmarks of a channel.",
    input: z.object({ channel: z.string().optional() }),
    progress: () => "checking pins and bookmarks",
    run: async (a, ctx) => {
      const channel = await readChannelId(ctx.app, ctx.turn, a.channel);
      await prepareChannelRead(ctx.app, ctx.turn, channel);
      const [pins, marks] = await Promise.allSettled([
        ctx.app.slack.call("pins.list", { channel }),
        ctx.app.slack.call("bookmarks.list", { channel_id: channel }),
      ]);
      const pinned = pins.status === "fulfilled" ? (pins.value.items ?? []).filter((i: any) => i.message && readable(ctx, i.message)).slice(0, 10) : [];
      // Bookmark URLs with credentials or query strings can carry tokens.
      const bookmarks = marks.status === "fulfilled" ? (marks.value.bookmarks ?? []).filter((b: any) => { try { const u = new URL(b.link); return !u.username && !u.search; } catch { return false; } }).slice(0, 15).map((b: any) => ({ title: b.title, link: b.link })) : [];
      return { pins: await Promise.all(pinned.map((i: any) => line(ctx, channel, i.message))), bookmarks };
    },
  },
  {
    name: "react", group: "core",
    description: "Add or remove an emoji reaction on a message in this conversation. Use instead of a reply when a reaction is enough.",
    input: z.object({ emoji: z.string(), ts: z.string().optional(), remove: z.boolean().optional() }),
    run: async (a, ctx) => {
      const name = String(a.emoji).replaceAll(":", "").trim();
      await ctx.app.slack.call(a.remove ? "reactions.remove" : "reactions.add", { channel: ctx.turn.channel, timestamp: a.ts ?? ctx.turn.ts, name });
      return { done: true };
    },
  },
  {
    name: "skip", group: "core",
    description: "Say nothing: the message wasn't for you or needs no reply.",
    input: z.object({}),
    run: async () => ({ skipped: true }),
  },
  {
    name: "search_emoji", group: "slack",
    description: "Find workspace emoji names matching a word.",
    input: z.object({ query: z.string() }),
    run: async (a, ctx) => {
      let names = ctx.app.store.get<string[]>("emoji:names");
      if (!names) {
        const r = await ctx.app.slack.call("emoji.list", {});
        names = Object.keys(r.emoji ?? {});
        ctx.app.store.put("emoji:names", names, 60 * 60_000);
      }
      const q = a.query.toLowerCase();
      return names.filter((n) => n.includes(q)).slice(0, 40);
    },
  },
  {
    name: "private_search", group: "slack", owner: true, dm: true,
    description: "Search the owner's private channels and DMs with Slack's search (owner DM only).",
    input: z.object({ query: z.string(), where: z.enum(["private_channels", "dms"]) }),
    progress: () => "searching your private messages",
    run: async (a, ctx) => {
      const token = ctx.app.config.ownerSearchToken;
      if (token) {
        const who = await ctx.app.slack.call("auth.test", {}, { token });
        if (who.user_id !== ctx.turn.user) return { error: "the search token belongs to someone else" };
      }
      if (!token && !ctx.turn.actionToken) return { error: "private search isn't authorised yet" };
      const r = await ctx.app.slack.call("assistant.search.context", {
        query: cut(a.query, 250), ...(ctx.turn.actionToken ? { action_token: ctx.turn.actionToken } : {}),
        channel_types: a.where === "dms" ? ["im", "mpim"] : ["private_channel"], content_types: ["messages"], limit: 8,
      }, token ? { token } : {});
      ctx.turn.privateSources.add(ctx.turn.channel);
      return { results: (r.results?.messages ?? []).map((m: any) => ({ who: m.author_name, channel: m.channel_name, text: cut(m.content ?? "", 300), link: m.permalink })) };
    },
  },
  {
    name: "member_email", group: "slack", owner: true, dm: true,
    description: "A workspace member's visible email (owner DM only).",
    input: z.object({ user: z.string() }),
    run: async (a, ctx) => {
      const id = userOf(a.user);
      if (!id) return { error: "tag them" };
      const { user } = await ctx.app.slack.call("users.info", { user: id });
      if (user.is_stranger || (ctx.app.config.teamId && user.team_id !== ctx.app.config.teamId)) return { error: "not a member of this workspace" };
      return { email: user.profile?.email ?? null };
    },
  },
  {
    name: "who_can_see", group: "slack",
    description: "Check whether a member is in a channel.",
    input: z.object({ channel: z.string(), user: z.string() }),
    run: async (a, ctx) => {
      const channel = await readChannelId(ctx.app, ctx.turn, a.channel);
      const info = await assertReadable(ctx.app, ctx.turn, channel);
      const id = userOf(a.user);
      return { channel: info.name, member: id ? await isMember(ctx.app, channel, id) : false };
    },
  },
];
