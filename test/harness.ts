// A fake Slack workspace and OpenAI, so replays run offline with no effects.
import { createHmac } from "node:crypto";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { createApp } from "../src/app";
import { Engine } from "../src/core/engine";
import { setConsent } from "../src/core/people";
import { handler } from "../src/slack/server";
import { fakeOpenAI, type Sent, type Step } from "./fake-openai";

export const OWNER = "UOWNER001";
export const NETIC = "UNETIC002";
export const JERRY = "UJERRY003";
export const BOT = "UBREEZY00";

const NAMES: Record<string, string> = { [OWNER]: "Wind", [NETIC]: "Netic", [JERRY]: "Jerry", [BOT]: "Breezy" };

export interface Channel { name: string; private?: boolean; members: string[]; messages: any[] }

export async function world(script: Step[] | ((s: Sent) => Step) = () => ({ text: "ok" })) {
  const channels: Record<string, Channel> = {
    CGENERAL1: { name: "loadout", members: [OWNER, NETIC, JERRY, BOT], messages: [] },
    CCOVE0001: { name: "winds-cove", members: [OWNER, BOT], messages: [] },
    GSECRET01: { name: "secret-plans", private: true, members: [OWNER, BOT], messages: [] },
  };
  const calls: { method: string; params: any }[] = [];
  const ai = fakeOpenAI(script);
  const decisions: string[] = [];
  let decision = 0.9;
  let ts = 1_000_000;
  const nextTs = () => `${(ts++).toString()}.000100`;

  const slackApi = (method: string, p: any) => {
    calls.push({ method, params: p });
    const ch = channels[p.channel] ?? channels[p.channel_id];
    switch (method) {
      case "auth.test": return { user_id: BOT, user: "breezy", team_id: "T1", url: "https://hackclub.slack.com/" };
      case "users.info": return { user: { id: p.user, team_id: "T1", profile: { display_name: NAMES[p.user] ?? p.user, email: "x@example.com" } } };
      case "conversations.info":
        if (p.channel.startsWith("D")) return { channel: { id: p.channel, is_im: true } };
        if (!ch) throw new Error("channel_not_found");
        return { channel: { id: p.channel, name: ch.name, is_private: !!ch.private, is_member: ch.members.includes(BOT) } };
      case "conversations.members": return { members: ch?.members ?? [] };
      case "conversations.replies": return { messages: (ch?.messages ?? []).filter((m) => m.ts === p.ts || m.thread_ts === p.ts) };
      case "conversations.history": return { messages: [...(ch?.messages ?? [])].filter((m) => !m.thread_ts || m.thread_ts === m.ts).reverse() };
      case "users.conversations": return { channels: Object.entries(channels).filter(([, c]) => !c.private).map(([id, c]) => ({ id, name: c.name })) };
      case "conversations.open": return { channel: { id: `D${p.users.slice(1)}` } };
      case "chat.postMessage": case "chat.postEphemeral": {
        const m = { ts: nextTs(), user: BOT, text: p.text, thread_ts: p.thread_ts };
        if (ch && method === "chat.postMessage") ch.messages.push(m);
        return { ts: m.ts };
      }
      case "chat.startStream": return { ts: nextTs() };
      default: return {};
    }
  };

  const network = (async (input: any, init?: any) => {
    const url = new URL(String(input?.url ?? input));
    if (url.hostname === "slack.com" && url.pathname.startsWith("/api/")) {
      const method = url.pathname.slice(5);
      const raw = String(init?.body ?? "");
      const params = raw.startsWith("{") ? JSON.parse(raw) : Object.fromEntries(new URLSearchParams(raw));
      try { return Response.json({ ok: true, ...slackApi(method, params) }); }
      catch (e) { return Response.json({ ok: false, error: (e as Error).message }); }
    }
    if (url.hostname === "api.openai.com" && url.pathname.endsWith("/decisions")) {
      decisions.push(String(init?.body));
      return Response.json({ answers: [{ type: "predicate", probability: decision }], usage: { input_tokens: 50, output_tokens: 0 } });
    }
    if (url.hostname === "api.openai.com") return ai.fetch(input, init);
    throw new Error(`unexpected network call to ${url.hostname}`);
  }) as typeof fetch;

  const dataDir = mkdtempSync(`${tmpdir()}/breezy-test-`);
  const app = await createApp({
    dataDir, slackBotToken: "xoxb-test", signingSecret: "secret", teamId: "T1", ownerId: OWNER, openaiKey: "sk-test",
    instaboxKey: "", instaboxMachine: "", githubToken: "", githubRepos: [], agentmailKey: "", agentmailInbox: "", welcomeChannel: "", aiChannel: "", logsChannel: "", optInChannel: "", publicProfile: "",
  }, network);
  for (const u of [OWNER, NETIC, JERRY]) setConsent(app, u, true);
  const engine = new Engine(app);

  // Deliver one Slack message and wait until Breezy is done with it.
  async function say(user: string, text: string, opts: { channel?: string; thread?: string; files?: any[] } = {}) {
    const channel = opts.channel ?? "CGENERAL1";
    const event: any = { type: "message", user, text, channel, ts: nextTs(), thread_ts: opts.thread, channel_type: channel.startsWith("D") ? "im" : channels[channel]?.private ? "group" : "channel", files: opts.files };
    channels[channel]?.messages.push(event);
    const before = calls.length;
    await engine.onEvent({ type: "event_callback", team_id: "T1", event_id: `Ev${event.ts}`, event });
    await settle(engine);
    const since = calls.slice(before);
    const posts = since.filter((c) => c.method === "chat.postMessage" || c.method === "chat.stopStream" || c.method === "chat.postEphemeral")
      .map((c) => ({ method: c.method, channel: c.params.channel, thread: c.params.thread_ts, user: c.params.user, text: c.params.text ?? c.params.blocks?.map((b: any) => b.text?.text ?? b.text).join("\n") ?? "" }))
      .filter((p) => p.text);
    return { ts: event.ts, calls: since, posts, reply: posts.map((p) => p.text).join("\n") };
  }

  const http = handler(app, engine);
  function signed(body: string, type = "application/json") {
    const t = String(Math.floor(Date.now() / 1000));
    return new Request("http://local/slack/events", { method: "POST", body, headers: { "content-type": type, "x-slack-request-timestamp": t, "x-slack-signature": `v0=${createHmac("sha256", "secret").update(`v0:${t}:${body}`).digest("hex")}` } });
  }

  return { app, engine, channels, calls, ai, say, http, signed, decisions, setDecision: (p: number) => { decision = p; }, sent: ai.sent };
}

export async function settle(engine: Engine) {
  for (let i = 0; i < 400; i++) {
    await new Promise((r) => setTimeout(r, 5));
    if (engine.idle()) return;
  }
  throw new Error("turn did not finish");
}

// The last user-facing input the model was given.
export const inputText = (sent: Sent[]) => JSON.stringify(sent.filter((s) => s.url.endsWith("/responses")).at(-1)?.body.input ?? "");
