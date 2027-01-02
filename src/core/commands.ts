// "!command" in a message, or "/breezy command". Most answer from records with
// no model call; the writing ones hand a clear prompt to the agent.
import { addFact, factLine, forgetFact, shownHere, visibleSql, type Fact } from "../memory/facts";
import { DAY, now } from "../store";
import { cut } from "../slack/text";
import { addSchedule, nextRun, runsOf, setSchedule } from "../tools/schedule";
import { catalog } from "../tools/library";
import { deleteSkill, saveSkill, useSkill } from "../tools/skills";
import { VERSION } from "../tools/self";
import { budgetText } from "./capabilities";
import { logModeration } from "./modlog";
import { ban, bans, duration, setConsent, unban } from "./people";
import { replyThread, type App, type Turn } from "./turn";

export type Result = { reply: string } | { prompt: string } | null;
type Ctx = { app: App; turn: Turn; args: string };

const usd = (n: number) => `$${(n / 1e6).toFixed(2)}`;
const when = (ms: number) => `<!date^${Math.floor(ms / 1000)}^{date_short_pretty} {time}|${new Date(ms).toISOString()}>`;
const ownerOnly = { reply: "that one's owner only." };
const mentioned = (s: string) => /<@([UW][A-Z0-9]+)/.exec(s)?.[1];
const ask = (lead: string) => ({ args }: Ctx) => (args ? { prompt: `${lead}\n\n${args}` } : { reply: "add what u want me to look at after the command." });

function remind({ app, turn, args }: Ctx): Result {
  const [length = "", ...rest] = args.split(/\s+/);
  const ms = duration(length);
  const text = rest.join(" ").replace(/^to /, "");
  if (!ms || ms > 365 * DAY || !text) return { reply: "like `!remind 20m check the build` (m, h, d or w)." };
  const sid = addSchedule(app, turn.user, "reminder", text, {}, now() + ms, turn.isDM ? turn.channel : "", turn.isDM ? replyThread(turn) ?? "" : "");
  return { reply: `ight, ${when(now() + ms)} in your DMs. \`!unremind ${sid}\` to cancel.` };
}

function recurring({ app, turn }: Ctx, spec: { cron?: string; timezone?: string; every_minutes?: number }, prompt: string): Result {
  if (!prompt) return { reply: "add what i should do." };
  try {
    const next = nextRun(spec);
    const sid = addSchedule(app, turn.user, "recurring", prompt, spec, next, turn.channel, replyThread(turn) ?? "");
    return { reply: `scheduled \`${sid}\`, next ${when(next)}. \`!runs ${sid}\` shows how it went.` };
  } catch (e) {
    return { reply: (e as Error).message };
  }
}

function listSchedules({ app, turn }: Ctx, reminders: boolean): Result {
  const rows = app.store.all<any>("SELECT id, kind, prompt, next, status FROM schedules WHERE user = ? AND status IN ('active','paused') AND (kind = 'reminder') = ? ORDER BY next LIMIT 20", turn.user, reminders ? 1 : 0);
  if (!rows.length) return { reply: reminders ? "no reminders." : "no schedules or watches." };
  return { reply: rows.map((r) => `\`${r.id}\` ${r.status === "paused" ? "(paused) " : ""}${when(r.next)} ${cut(r.prompt, 100)}`).join("\n") };
}

const change = (op: "pause" | "resume" | "delete") => ({ app, turn, args }: Ctx): Result =>
  ({ reply: setSchedule(app, turn.user, args.trim(), op) ? `${op}d \`${args.trim()}\`.` : "no schedule of yours with that id." });

interface Command { help: string; owner?: boolean; run: (c: Ctx) => Result | Promise<Result> }

export const COMMANDS: Record<string, Command> = {
  help: { help: "this list", run: ({ turn }) => ({ reply: helpText(turn.isOwner) }) },
  status: {
    help: "am i ok", run: ({ app, turn }) => {
      const lines = [`breezy ${VERSION}, up ${Math.round(process.uptime() / 3600)}h, using ${Math.round(process.memoryUsage().rss / 1048576)} MiB.`];
      if (turn.isOwner) {
        const q = app.store.one<{ jobs: number; schedules: number }>("SELECT (SELECT count(*) FROM jobs WHERE status IN ('queued','running')) jobs, (SELECT count(*) FROM schedules WHERE status = 'active') schedules")!;
        const errors = app.store.one<{ n: number }>("SELECT count(*) n FROM turns WHERE at > ? AND status NOT IN ('ok','stopped','steered')", now() - DAY)!.n;
        lines.push(budgetText(app, true), `${q.schedules} schedules, ${q.jobs} jobs going, ${errors} failed answers in 24h.`);
      }
      return { reply: lines.join("\n") };
    },
  },
  usage: {
    help: "what's been spent", run: ({ app, turn }) => {
      const mine = app.store.one<{ n: number; cost: number }>("SELECT count(*) n, coalesce(sum(cost), 0) cost FROM turns WHERE user = ? AND at > ?", turn.user, now() - 30 * DAY)!;
      return { reply: `${budgetText(app, turn.isOwner)}\nyou: ${mine.n} answers in 30 days, ${usd(mine.cost)}.` };
    },
  },
  whoami: { help: "who i think you are", run: ({ turn }) => ({ reply: `you're <@${turn.user}> (\`${turn.user}\`)${turn.isOwner ? ", my owner" : ""}.` }) },

  memories: {
    help: "what i remember that's visible here", run: ({ app, turn }) => {
      const v = visibleSql(turn);
      const rows = app.store.all<Fact>(`SELECT * FROM facts WHERE ${v.where} ORDER BY updated DESC LIMIT 25`, ...v.args).filter((f) => shownHere(turn, f));
      return { reply: rows.length ? rows.map(factLine).join("\n") : "nothing yet." };
    },
  },
  remember: {
    help: "<fact> save something", run: ({ app, turn, args }) => {
      const f = args && addFact(app, { user: turn.user, scope: turn.isDM ? "user" : "channel", channel: turn.channel, thread: replyThread(turn) ?? turn.ts, private: turn.channelType === "channel" ? 0 : 1, kind: "fact", body: args, ts: turn.ts });
      return { reply: f ? `got it (\`${f.id}\`).` : "give me something to remember (no passwords or keys)." };
    },
  },
  forget: { help: "<id> drop a memory", run: ({ app, turn, args }) => ({ reply: forgetFact(app, turn, args.trim()) ? "forgot it." : "no memory of yours with that id." }) },

  remind: { help: "<20m|2h|3d> <text>", run: remind },
  reminders: { help: "your reminders", run: (c) => listSchedules(c, true) },
  unremind: { help: "<id> cancel a reminder", run: change("delete") },
  every: {
    help: "<1h> <prompt> repeat something here", owner: true, run: (c) => {
      const [length = "", ...rest] = c.args.split(/\s+/);
      const ms = duration(length);
      return ms ? recurring(c, { every_minutes: Math.round(ms / 60_000) }, rest.join(" ")) : { reply: "like `!every 6h check the latest release`." };
    },
  },
  daily: {
    help: "<09:00> <prompt> every day, Dubai time", owner: true, run: (c) => {
      const m = /^(?:([A-Za-z_]+\/[A-Za-z_]+)\s+)?(\d{1,2}):(\d{2})\s+(.+)$/s.exec(c.args);
      if (!m || Number(m[2]) > 23 || Number(m[3]) > 59) return { reply: "like `!daily 09:00 post the standup reminder`." };
      return recurring(c, { cron: `${Number(m[3])} ${Number(m[2])} * * *`, timezone: m[1] }, m[4]!);
    },
  },
  cron: {
    help: "<m h dom mon dow> | <prompt>", owner: true, run: (c) => {
      const m = /^(?:([A-Za-z_]+\/[A-Za-z_]+)\s+)?([^|]+)\|(.+)$/s.exec(c.args);
      if (!m || m[2]!.trim().split(/\s+/).length !== 5) return { reply: "like `!cron 0 9 * * 1-5 | morning brief`." };
      return recurring(c, { cron: m[2]!.trim(), timezone: m[1] }, m[3]!.trim());
    },
  },
  tasks: { help: "your schedules and watches", run: (c) => listSchedules(c, false) },
  pause: { help: "<id> pause a schedule", run: change("pause") },
  resume: { help: "<id> resume it", run: change("resume") },
  delete: { help: "<id> delete it", run: change("delete") },
  runs: {
    help: "<id> recent runs", run: ({ app, turn, args }) => {
      const sid = args.trim();
      if (!app.store.one("SELECT 1 FROM schedules WHERE id = ? AND (user = ? OR ?)", sid, turn.user, turn.isOwner ? 1 : 0)) return { reply: "no schedule of yours with that id." };
      const rows = runsOf(app, sid);
      return { reply: rows.length ? rows.map((r) => `${r.ok ? "ok" : "failed"} ${when(r.at)}${r.note ? ` ${cut(r.note, 80)}` : ""}`).join("\n") : "no runs yet." };
    },
  },

  audit: {
    help: "[me|#channel|@user] [days] go through slack", run: ({ args }) => {
      const days = /\b(\d{1,2})\s*d?(ays)?\b/.exec(args.replace(/<[^>]+>/g, ""))?.[1] ?? "14";
      const channel = /<#([CG][A-Z0-9]+)/.exec(args)?.[1], user = mentioned(args);
      const target = channel ? `the channel <#${channel}>` : user ? `the member <@${user}>` : "me";
      return { prompt: `Audit ${target} over the last ${days} days with the audit tool.` };
    },
  },
  summary: { help: "sum up this thread", run: ({ args }) => ({ prompt: `Summarize this thread: decisions, open questions and next steps, with links. ${args}`.trim() }) },
  brief: { help: "<topic> what slack says about it", run: ask("Search Slack for this and give a short brief with numbered source links:") },
  digest: { help: "what happened in this channel", run: ({ args }) => ({ prompt: `Give a digest of the recent messages in ${args || "this channel"}: what happened, decisions and anything waiting on someone, with links.` }) },
  search: { help: "<query> search the web", run: ask("Search the web and answer with sources:") },
  plan: { help: "<task> a plan", run: ask("Make a concrete, ordered plan with the risks that matter:") },
  debug: { help: "<problem>", run: ask("Debug this. Find the likely cause, say how to confirm it, then the fix:") },
  write: { help: "<what>", run: ask("Write this. Return only the draft:") },
  explain: { help: "<what>", run: ask("Explain this clearly with an example:") },
  decide: { help: "<options>", run: ask("Help decide: compare the options against what matters and recommend one:") },
  deep: { help: "<question> think harder", run: ask("Think this through carefully, step by step, and check claims with tools:") },
  image: { help: "<prompt> draw it", run: ask("Generate an image of:") },
  bookmark: {
    help: "mark your place in this thread", run: ({ app, turn }) => {
      app.store.put(`bookmark:${turn.user}:${turn.channel}:${replyThread(turn) ?? "top"}`, turn.ts, 30 * DAY);
      return { reply: "saved your place. `!new` shows what came after." };
    },
  },
  new: {
    help: "what's new since your bookmark", run: ({ app, turn }) => {
      const ts = app.store.get<string>(`bookmark:${turn.user}:${turn.channel}:${replyThread(turn) ?? "top"}`);
      return ts ? { prompt: `Summarize only the messages in ${turn.threadTs ? "this thread" : "this channel"} sent after ts ${ts} (my bookmark). Say if there's nothing new.` } : { reply: "no bookmark here yet. `!bookmark` first." };
    },
  },

  skills: { help: "available skills", run: ({ app }) => ({ reply: catalog(app).map((s) => `\`${s.name}\` ${s.about}`).join("\n") || "no skills yet." }) },
  skill: {
    help: "<name> [input] run a skill", run: ({ app, args }) => {
      const [name = "", ...rest] = args.split(/\s+/);
      const s = useSkill(app, name.toLowerCase());
      return s ? { prompt: `Follow this skill "${s.name}":\n${s.body}\n\nInput: ${rest.join(" ") || "(none)"}` } : { reply: "no skill by that name. `!skills` lists them." };
    },
  },
  teach: {
    help: "<name> | <when> | <steps>", owner: true, run: ({ app, turn, args }) => {
      const [name = "", about = "", ...body] = args.split("|");
      const error = saveSkill(app, turn.user, name.trim().toLowerCase(), about, body.join("|"));
      return { reply: error ?? `learned \`${name.trim().toLowerCase()}\`.` };
    },
  },
  unteach: { help: "<name> forget a skill", owner: true, run: ({ app, turn, args }) => ({ reply: deleteSkill(app, turn.user, args.trim().toLowerCase()) ? "forgot it." : "no skill by that name." }) },

  ban: {
    help: "@user [1h|7d|perm] [reason]", owner: true, run: async ({ app, turn, args }) => {
      const target = mentioned(args);
      if (!target || target === app.config.ownerId) return { reply: "tag someone else." };
      const [, length = "1h", reason = ""] = /^<@[^>]+>\s*(perm|\d+[mhdw])?\s*(.*)$/s.exec(args.trim()) ?? [];
      const b = ban(app, turn.user, target, length || "1h", reason);
      await logModeration(app, `banned <@${target}> ${b.until ? `for ${length || "1h"}` : "permanently"}${reason ? `: ${reason}` : ""}`);
      return { reply: `banned <@${target}> ${b.until ? `until ${when(b.until)}` : "permanently"}.` };
    },
  },
  unban: {
    help: "@user", owner: true, run: async ({ app, turn, args }) => {
      const target = mentioned(args);
      if (!target) return { reply: "tag someone." };
      unban(app, turn.user, target);
      await logModeration(app, `unbanned <@${target}>`);
      return { reply: `<@${target}> is unbanned.` };
    },
  },
  bans: { help: "who's banned", owner: true, run: ({ app }) => ({ reply: bans(app).map((b) => `<@${b.user}> ${b.until ? `until ${when(b.until)}` : "permanent"} ${b.reason}`).join("\n") || "nobody." }) },
  limit: {
    help: "@user <dollars> monthly cap", owner: true, run: ({ app, turn, args }) => {
      const target = mentioned(args);
      const dollars = Number(args.replace(/<@[^>]+>/, "").replace("$", "").trim());
      if (!target || !Number.isFinite(dollars) || dollars < 0 || dollars > 25) return { reply: "like `!limit @someone 2` (0 to 25)." };
      app.budget.setLimit(`user:${target}`, dollars * 1e6);
      app.store.audit(turn.user, "limit", `${target} ${dollars}`);
      return { reply: `<@${target}> is capped at ${usd(dollars * 1e6)} a month.` };
    },
  },
  quiet: {
    help: "<22-07|off> mute scheduled posts", owner: true, run: ({ app, args }) => {
      if (args.trim() === "off") { app.store.del("quiet"); return { reply: "quiet hours off." }; }
      const m = /^(\d{1,2})-(\d{1,2})$/.exec(args.trim());
      if (!m || Number(m[1]) > 23 || Number(m[2]) > 23 || m[1] === m[2]) return { reply: "like `!quiet 22-07` or `!quiet off`." };
      app.store.put("quiet", [Number(m[1]), Number(m[2])]);
      return { reply: `scheduled posts stay quiet ${args.trim()} Dubai time.` };
    },
  },
  optin: { help: "let me reply to you", run: ({ app, turn }) => { setConsent(app, turn.user, true); return { reply: "you're in." }; } },
  optout: { help: "stop and forget you", run: ({ app, turn }) => { setConsent(app, turn.user, false); return { reply: "done. i forgot what i remembered about you." }; } },
};

export function helpText(owner: boolean): string {
  const lines = Object.entries(COMMANDS).filter(([, c]) => owner || !c.owner).map(([n, c]) => `\`!${n}\` ${c.help}`);
  return `just talk to me normally, or use a shortcut. also \`!stop\`, \`!leave\`, \`!join\`.\n${lines.join("\n")}`;
}

export function parseCommand(text: string): { name: string; args: string } | null {
  const m = /^!([a-z]+)(?:\s+([\s\S]*))?$/i.exec(text.trim());
  return m && COMMANDS[m[1]!.toLowerCase()] ? { name: m[1]!.toLowerCase(), args: (m[2] ?? "").trim() } : null;
}

export async function runCommand(app: App, turn: Turn, name: string, args: string): Promise<Result> {
  const command = COMMANDS[name]!;
  if (command.owner && !turn.isOwner) return ownerOnly;
  try { return await command.run({ app, turn, args }); }
  catch (error) { return { reply: (error as Error).message }; }
}
