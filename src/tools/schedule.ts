// Reminders, recurring prompts and GitHub watches.
import {searchShops} from "./shops";
import { Cron } from "croner";
import { z } from "zod";
import { replyThread, type App } from "../core/turn";
import { id, now } from "../store";
import { cut } from "../slack/text";
import { api, readerFor, validRepo } from "./github";
import type { Ctx, Def } from "./common";

const MIN = 60_000;

export function nextRun(spec: { cron?: string; timezone?: string; every_minutes?: number }, after = now()): number {
  if (spec.cron) {
    const next = new Cron(spec.cron, { timezone: spec.timezone ?? "Asia/Dubai" }).nextRun(new Date(after));
    if (!next) throw new Error("that schedule never runs");
    const second = new Cron(spec.cron, { timezone: spec.timezone ?? "Asia/Dubai" }).nextRun(next);
    if (second && second.getTime() - next.getTime() < 15 * MIN) throw new Error("schedules run at most every 15 minutes");
    return next.getTime();
  }
  if (!spec.every_minutes || spec.every_minutes < 15) throw new Error("schedules run at most every 15 minutes");
  return after + spec.every_minutes * MIN;
}

export function addSchedule(app: App, user: string, kind: "reminder" | "recurring" | "watch", prompt: string, spec: object, next: number, channel: string, thread: string) {
  const count = app.store.one<{ n: number }>("SELECT count(*) n FROM schedules WHERE user = ? AND status = 'active'", user)!.n;
  if (count >= 20) throw new Error("you have 20 active reminders already");
  const sid = id().slice(0, 8);
  app.store.run("INSERT INTO schedules(id, kind, user, channel, thread, prompt, spec, next, created) VALUES(?,?,?,?,?,?,?,?,?)",
    sid, kind, user, channel, thread, prompt, JSON.stringify(spec), next, now());
  return sid;
}
const add = (ctx: Ctx, kind: "reminder" | "recurring" | "watch", prompt: string, spec: object, next: number, channel: string, thread: string) =>
  addSchedule(ctx.app, ctx.turn.user, kind, prompt, spec, next, channel, thread);

// Pause, resume or delete one of your own (the owner can manage any).
export function setSchedule(app: App, user: string, sid: string, op: "pause" | "resume" | "delete"): boolean {
  const s = app.store.one<{ user: string; status: string; spec: string; kind: string; next: number }>("SELECT * FROM schedules WHERE id = ? AND status != 'done'", sid);
  if (!s || (s.user !== user && user !== app.config.ownerId)) return false;
  if (op === "delete") app.store.run("UPDATE schedules SET status = 'done' WHERE id = ?", sid);
  else if (op === "pause") app.store.run("UPDATE schedules SET status = 'paused' WHERE id = ?", sid);
  else {
    const spec = JSON.parse(s.spec);
    const next = s.kind === "recurring" ? nextRun(spec) : Math.max(s.next, now() + 60_000);
    app.store.run("UPDATE schedules SET status = 'active', failures = 0, next = ? WHERE id = ?", next, sid);
  }
  return true;
}
export const runsOf = (app: App, sid: string) => app.store.all<{ at: number; ok: number; note: string }>("SELECT at, ok, note FROM runs WHERE schedule = ? ORDER BY at DESC LIMIT 10", sid);

export async function watchState(app: Ctx["app"], token: string | null, repo: string, number: number, what = "activity"): Promise<string> {
  if (what === "deployments") {
    const [d] = await api(app, token, "GET", `/repos/${repo}/deployments?per_page=1`);
    if (!d) return "none";
    const [s] = await api(app, token, "GET", `/repos/${repo}/deployments/${d.id}/statuses?per_page=1`);
    return `${d.environment} ${String(d.sha).slice(0, 7)} ${s?.state ?? "pending"}`;
  }
  if (what === "checks") {
    const pr = await api(app, token, "GET", `/repos/${repo}/pulls/${number}`);
    const r = await api(app, token, "GET", `/repos/${repo}/commits/${pr.head.sha}/check-runs?per_page=50`);
    const count: Record<string, number> = {};
    for (const c of r.check_runs) count[c.conclusion ?? c.status] = (count[c.conclusion ?? c.status] ?? 0) + 1;
    return Object.entries(count).sort().map(([k, n]) => `${n} ${k}`).join(", ") || "no checks";
  }
  const i = await api(app, token, "GET", `/repos/${repo}/issues/${number}`);
  return JSON.stringify([i.state, i.comments, i.updated_at, i.pull_request?.merged_at ?? null]);
}

export async function catalogState(app:App,spec:{source:string;query:string;country?:string}){
 const data=await searchShops(app,spec.source,spec.query,spec.country);
 if(!Object.keys(data.coverage).length || Object.values(data.coverage).some((c:any)=>typeof c!=="object"||c.warning||c.stale||c.coverage))throw Error("waiting for a complete catalog refresh");
 if(data.next)throw Error("narrow the watch to ten results or fewer");
 const clean=(s:string)=>s.replace(/[<>&@\n]/g," ").slice(0,150);
 return data.items.map((r:any)=>[r.shop,clean(r.name),r.price,r.hours&&r.hours+"h",r.tickets&&r.tickets+" tickets",r.valuePerHour&&"$"+r.valuePerHour+"/h",r.excluded&&"excluded",r.startDate,r.endDate&&"ends "+r.endDate].filter(Boolean).join(" · ")).sort().join("\n")||"no matching items";
}
export const scheduleTools: Def[] = [
 {
  name:"watch_catalog",group:"schedule",dm:true,
  description:"Opt in to DMs for grant prices, availability or program deadline changes every 30 minutes for 7 days. Use programs for dates.",
  input:z.object({source:z.enum(["programs","crossroads","phantom","tty","taiyaki","torque","forge"]),query:z.string().trim().min(2).max(60).regex(/^[\p{L}\p{N} $'().-]+$/u),country:z.string().regex(/^[A-Za-z]{2}$/).optional()}),
  run:async(a,ctx)=>{
    if(!/\b(watch|alert|notify|track|let me know|tell me when|ping me)\b/i.test(ctx.turn.text))return {error:"ask to start a watch first"};
    if(!ctx.turn.isOwner && ctx.app.store.get("feature:off:slack"))return {error:"catalog access disabled"};
    const spec={...a,what:"catalog",state:await catalogState(ctx.app,a),until:now()+7*24*60*MIN};
    return {id:add(ctx,"watch",a.source+" "+a.query,spec,now()+30*MIN,ctx.turn.channel,""),baseline:spec.state,until:new Date(spec.until).toISOString()};
  }
 },
  {
    name: "remind_me", group: "schedule",
    description: "One-time reminder, delivered as a DM. Give in_minutes, or at as ISO time with offset (default zone Asia/Dubai +04:00).",
    input: z.object({ text: z.string().min(1).max(500), in_minutes: z.number().positive().max(525_600).optional(), at: z.string().optional() }),
    run: async (a, ctx) => {
      const when = a.in_minutes ? now() + a.in_minutes * MIN : Date.parse(a.at ?? "");
      if (!Number.isFinite(when) || when < now() + 30_000) return { error: "give a future time" };
      const sid = add(ctx, "reminder", a.text, {}, when, ctx.turn.isDM ? ctx.turn.channel : "", ctx.turn.isDM ? replyThread(ctx.turn) ?? "" : "");
      return { id: sid, at: new Date(when).toLocaleString("en-US", { timeZone: "Asia/Dubai" }) + " Dubai" };
    },
  },
  {
    name: "schedule_prompt", group: "schedule", owner: true,
    description: "Run a prompt repeatedly and post the result here: cron (5 fields, default Asia/Dubai) or every_minutes (min 15). Each run is read-only.",
    input: z.object({ prompt: z.string().min(3).max(1000), cron: z.string().optional(), timezone: z.string().optional(), every_minutes: z.number().int().optional() }),
    run: async (a, ctx) => {
      const spec = { cron: a.cron, timezone: a.timezone, every_minutes: a.every_minutes };
      const next = nextRun(spec);
      const sid = add(ctx, "recurring", a.prompt, spec, next, ctx.turn.channel, replyThread(ctx.turn) ?? "");
      return { id: sid, next: new Date(next).toLocaleString("en-US", { timeZone: a.timezone ?? "Asia/Dubai" }) };
    },
  },
  {
    name: "watch_github", group: "schedule", dm: true,
    description: "DM the requester when something changes, for up to 7 days: an issue/PR, a PR's CI checks, or the repo's latest deployment.",
    input: z.object({ repo: z.string(), number: z.number().int().optional(), what: z.enum(["activity", "checks", "deployments"]).optional() }),
    run: async (a, ctx) => {
      if (!validRepo(a.repo)) return { error: "give owner/name" };
      const what = a.what ?? "activity";
      if (what !== "deployments" && !a.number) return { error: "give the issue or PR number" };
      const { token } = await readerFor(ctx, a.repo);
      const state = await watchState(ctx.app, token, a.repo, a.number ?? 0, what);
      const n = ctx.app.store.one<{ n: number }>("SELECT count(*) n FROM schedules WHERE kind = 'watch' AND status = 'active'")!.n;
      if (n >= 5) return { error: "five watches are already running" };
      const label = what === "deployments" ? `${a.repo} deployments` : `${a.repo}#${a.number}${what === "checks" ? " checks" : ""}`;
      return { id: add(ctx, "watch", label, { repo: a.repo, number: a.number ?? 0, what, state, until: now() + 7 * 24 * 60 * MIN }, now() + 5 * MIN, ctx.turn.channel, ""), every: "5 minutes" };
    },
  },
  {
    name: "my_schedules", group: "schedule",
    description: "List the requester's reminders, schedules and watches (with recent runs), or pause, resume or delete one by id.",
    input: z.object({ op: z.enum(["list", "pause", "resume", "delete", "runs"]).optional(), id: z.string().optional() }),
    run: async (a, ctx) => {
      if (a.op === "runs") return a.id && ctx.app.store.one("SELECT 1 FROM schedules WHERE id = ? AND (user = ? OR ?)", a.id, ctx.turn.user, ctx.turn.isOwner ? 1 : 0) ? runsOf(ctx.app, a.id) : { error: "no such schedule of yours" };
      if (a.op && a.op !== "list") return a.id && setSchedule(ctx.app, ctx.turn.user, a.id, a.op) ? { [a.op]: a.id } : { error: "no such schedule of yours" };
      return ctx.app.store.all<any>("SELECT id, kind, prompt, next, failures FROM schedules WHERE user = ? AND status IN ('active','paused') ORDER BY next", ctx.turn.user)
        .map((s) => ({ ...s, prompt: cut(s.prompt, 120), next: new Date(s.next).toLocaleString("en-US", { timeZone: "Asia/Dubai" }) }));
    },
  },
];
