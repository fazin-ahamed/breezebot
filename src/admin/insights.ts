// Everything the dashboard shows. Counts, timings and costs; never other
// members' words.
import { statSync } from "node:fs";
import { join } from "node:path";
import { channelInfo } from "../core/access";
import { memberName } from "../core/people";
import type { App } from "../core/turn";
import { DAY, now } from "../store";
import { vmSecondsToday } from "../tools/sandbox";
import { VERSION } from "../tools/self";

const month = () => new Date().toISOString().slice(0, 7);
const one = <T>(app: App, sql: string, ...args: any[]) => app.store.one<T>(sql, ...args)!;
const count = (app: App, sql: string, ...args: any[]) => one<{ n: number }>(app, sql, ...args).n;

// Slack IDs to readable names, from cache where possible.
export async function names(app: App, ids: Iterable<string>): Promise<Record<string, string>> {
  const out: Record<string, string> = {};
  await Promise.all([...new Set(ids)].filter(Boolean).slice(0, 60).map(async (id) => {
    try {
      if (id.startsWith("D")) out[id] = "DM";
      else if (/^[CG]/.test(id)) out[id] = `#${(await channelInfo(app, id)).name}`;
      else if (/^[UW]/.test(id)) out[id] = await memberName(app, id);
    } catch { /* keep the ID */ }
  }));
  return out;
}

const percentile = (sorted: number[], p: number) => (sorted.length ? sorted[Math.min(sorted.length - 1, Math.floor(p * sorted.length))]! : 0);

const turnRows = (app: App, since: number, limit: number) =>
  app.store.all<any>("SELECT t.id, t.at, t.user, t.channel, t.kind, t.model, t.steps, t.tools, t.ms, coalesce(u.cost,t.cost) cost, u.input,u.cached,u.output,u.savings,u.calls,u.web,t.status, (SELECT vote FROM ratings r WHERE r.turn = t.id LIMIT 1) vote FROM turns t LEFT JOIN turn_usage u ON u.turn=t.id WHERE t.at >= ? ORDER BY t.at DESC LIMIT ?", since, limit)
    .map((t) => ({ ...t, tools: JSON.parse(t.tools || "[]") as string[] }));

export async function overview(app: App) {
  const t = now();
  const s = app.budget.summary();
  const today = Date.UTC(new Date().getUTCFullYear(), new Date().getUTCMonth(), new Date().getUTCDate());
  const start = today - 13 * DAY;
  const usage = app.store.all<any>("SELECT CAST((at - ?) / ? AS INTEGER) d, model, sum(cost) cost, sum(input) input, sum(cached) cached, sum(output) output, count(*) calls, sum(1 - ok) errors FROM usage WHERE at >= ? GROUP BY d, model", start, DAY, start);
  const models = [...new Set(usage.map((u) => u.model))].sort();
  const days = Array.from({ length: 14 }, (_, i) => {
    const rows = usage.filter((u) => u.d === i);
    const sum = (k: string) => rows.reduce((a, r) => a + (r[k] ?? 0), 0);
    return { date: new Date(start + i * DAY).toISOString().slice(0, 10), cost: sum("cost"), input: sum("input"), cached: sum("cached"), output: sum("output"), calls: sum("calls"), errors: sum("errors"), byModel: Object.fromEntries(rows.map((r) => [r.model, r.cost])) };
  });
  const monthStart = Date.UTC(new Date().getUTCFullYear(), new Date().getUTCMonth(), 1);
  const elapsed = Math.max(1, (t - monthStart) / DAY);
  const daysInMonth = new Date(Date.UTC(new Date().getUTCFullYear(), new Date().getUTCMonth() + 1, 0)).getUTCDate();

  const week = turnRows(app, t - 7 * DAY, 2000);
  const latency = week.filter((r) => r.status === "ok").map((r) => r.ms).sort((a, b) => a - b);
  // Seven days by 24 hours, in the owner's time zone (Dubai).
  const heat = Array.from({ length: 7 }, () => new Array(24).fill(0));
  for (const r of app.store.all<{ at: number }>("SELECT at FROM turns WHERE at >= ?", t - 28 * DAY)) {
    const local = new Date(r.at + 4 * 3_600_000);
    heat[(local.getUTCDay() + 6) % 7]![local.getUTCHours()]++;
  }
  const tools: Record<string, number> = {};
  for (const r of app.store.all<{ tools: string }>("SELECT tools FROM turns WHERE at >= ?", t - 14 * DAY)) for (const name of JSON.parse(r.tools || "[]")) if (name !== "load_tools") tools[name] = (tools[name] ?? 0) + 1;
  const people = app.store.all<any>("SELECT user, count(*) turns, sum(cost) cost FROM turns WHERE at >= ? GROUP BY user ORDER BY turns DESC LIMIT 6", t - 30 * DAY);
  const wind = turnRows(app, t - DAY, 300);
  const ratings = one<{ up: number; down: number }>(app, "SELECT coalesce(sum(vote = 'up'), 0) up, coalesce(sum(vote = 'down'), 0) down FROM ratings WHERE at >= ?", t - 30 * DAY);

  return {
    version: VERSION, now: t, budget: { ...s, limit: app.budget.limit("total") }, monthDay: elapsed, monthDays: daysInMonth,
    projection: Math.round((s.spent / elapsed) * daysInMonth), days, models,
    health: { rssMiB: Math.round(process.memoryUsage().rss / 1048576), uptime: Math.round(process.uptime()), paused: !!app.store.get("paused"), failures: wind.filter((r) => !["ok", "stopped", "steered"].includes(r.status)).length },
    speed: { p50: percentile(latency, 0.5), p95: percentile(latency, 0.95), answersToday: count(app, "SELECT count(*) n FROM turns WHERE at >= ?", today), answersWeek: week.length },
    wind, heat, tools: Object.entries(tools).sort((a, b) => b[1] - a[1]).slice(0, 10), people, ratings,
    upcoming: app.store.all<any>("SELECT id, kind, prompt, next, user FROM schedules WHERE status = 'active' ORDER BY next LIMIT 4").map((x) => ({ ...x, prompt: x.user === app.config.ownerId ? x.prompt : null })),
    names: await names(app, [...wind.flatMap((r) => [r.user, r.channel]), ...people.map((p) => p.user)]),
  };
}

export async function turns(app: App) {
  const rows = turnRows(app, now() - 30 * DAY, 200);
  return { turns: rows, names: await names(app, rows.flatMap((r) => [r.user, r.channel])) };
}

export async function people(app: App) {
  const m = month();
  const rows = app.store.all<any>(`
    SELECT c.user, c.status, c.at since,
      coalesce((SELECT amount FROM ledger WHERE month = ? AND scope = 'user:' || c.user), 0) spent,
      (SELECT count(*) FROM turns t WHERE t.user = c.user AND t.at >= ?) turns,
      (SELECT max(at) FROM turns t WHERE t.user = c.user) last,
      (SELECT count(*) FROM facts f WHERE f.user = c.user AND f.status = 'active') memories,
      (SELECT count(*) FROM schedules s WHERE s.user = c.user AND s.status = 'active') schedules,
      (SELECT count(*) FROM servers v WHERE v.user = c.user) servers
    FROM consent c ORDER BY turns DESC, c.at DESC LIMIT 100`, m, now() - 30 * DAY)
    .map((r) => ({ ...r, limit: app.budget.limit(`user:${r.user}`), banned: !!app.store.get(`ban:${r.user}`), owner: r.user === app.config.ownerId, github: !!app.store.get(`github:${r.user}`) }));
  return { people: rows, names: await names(app, rows.map((r) => r.user)) };
}

export function system(app: App) {
  const size = (f: string) => { try { return statSync(join(app.config.dataDir, f)).size + (() => { try { return statSync(join(app.config.dataDir, `${f}-wal`)).size; } catch { return 0; } })(); } catch { return 0; } };
  const t = now();
  return {
    version: VERSION, runtime: `Bun ${Bun.version}`, uptime: Math.round(process.uptime()), rssMiB: Math.round(process.memoryUsage().rss / 1048576),
    samples: app.store.all<{ at: number; rss: number }>("SELECT at, rss FROM samples WHERE at >= ? ORDER BY at", t - 2 * DAY),
    storage: [["State and logs", size("breezy.db")], ["Conversation memory", size("memory.db")]],
    vmSeconds: vmSecondsToday(app),
    models: [["Everyday", app.config.quickModel], ["Complex", app.config.model], ["Memory", app.config.memoryModel], ["Reply decisions", app.config.decisionModel], ["Embeddings", app.config.embeddingModel], ["Images", app.config.imageModel]],
    integrations: [
      ["OpenAI", !!app.config.openaiKey, "models"], ["GitHub token", !!app.config.githubToken, "read and self-fix"],
      ["GitHub sign-in", !!(app.config.githubClientId && app.config.credentialsKey), "members connect their own"], ["Slack search", !!app.config.ownerSearchToken, "your private audits"],
      ["Instabox VM", !!(app.config.instaboxKey && app.config.instaboxMachine), "run code"], ["AgentMail", !!(app.config.agentmailKey && app.config.agentmailInbox), "email"],
      ["Log channel", !!app.config.logsChannel, "moderation notices"],
    ],
    counts: {
      memories: count(app, "SELECT count(*) n FROM facts WHERE status = 'active'"), superseded: count(app, "SELECT count(*) n FROM facts WHERE status = 'superseded'"),
      turns: count(app, "SELECT count(*) n FROM turns"), skills: count(app, "SELECT count(*) n FROM skills"), servers: count(app, "SELECT count(*) n FROM servers"),
      confirmations: count(app, "SELECT count(*) n FROM confirmations WHERE used = 0 AND expires > ?", t),
    },
  };
}
