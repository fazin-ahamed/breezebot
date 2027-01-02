// Owner dashboard: a one-time code from Slack buys a one-hour cookie. Other
// members' words never appear here, only counts.
import { createHash, randomBytes } from "node:crypto";
import { BUFFER, FEATURE_DEFAULTS, IMAGE_BUDGET, LIMIT } from "../budget";
import { ban, unban } from "../core/people";
import {releaseState} from "../core/releases";
import {behavior} from "../core/adaptive";
import {suggestions} from "../core/learning";
import { guides } from "../tools/library";
import { deleteSkill, saveSkill, skills } from "../tools/skills";
import type { App } from "../core/turn";
import { addFact, supersede, type Fact } from "../memory/facts";
import { DAY, now } from "../store";
import { ALL_TOOLS } from "../tools/index";
import { GROUPS } from "../tools/common";
import { names, overview, people, system, turns } from "./insights";
import fonts from "./fonts.css" with { type: "text" };
import page from "./index.html" with { type: "text" };
import styles from "./app.css" with { type: "text" };
import script from "./app.client.js" with { type: "text" };

const sha = (s: string) => createHash("sha256").update(s).digest("hex");

export function newAdminCode(app: App): string {
  const code = randomBytes(5).toString("hex");
  app.store.put("admin:code", sha(code), 2 * 60_000);
  return code;
}

const SECURITY = {
  "content-security-policy": "default-src 'none'; script-src 'self'; style-src 'self'; font-src data:; connect-src 'self'; img-src 'self' data:; base-uri 'none'; form-action 'self'; frame-ancestors 'none'",
  "x-content-type-options": "nosniff", "referrer-policy": "no-referrer", "cache-control": "no-store",
};
const send = (body: string, type: string, status = 200, headers: Record<string, string> = {}) => new Response(body, { status, headers: { "content-type": type, ...SECURITY, ...headers } });
const json = (data: unknown, status = 200, headers: Record<string, string> = {}) => send(JSON.stringify(data), "application/json", status, headers);

function session(app: App, req: Request): boolean {
  const token = /(?:^|;\s*)breezy_admin=([a-f0-9]{64})/.exec(req.headers.get("cookie") ?? "")?.[1];
  return !!token && app.store.get(`admin:session:${sha(token)}`) === true;
}

let attempts: number[] = [];

export async function handleAdmin(app: App, req: Request, url: URL): Promise<Response> {
  if (req.method === "GET") {
    if (url.pathname === "/admin" || url.pathname === "/admin/") return send(page as unknown as string, "text/html; charset=utf-8");
    if (url.pathname === "/admin/app.css") return send(styles+`\n:root{--radius:${behavior.radius}px;--wind:${behavior.chart}}`, "text/css; charset=utf-8");
    if (url.pathname === "/admin/fonts.css") return send(fonts, "text/css; charset=utf-8", 200, { "cache-control": "public, max-age=604800" });
    if (url.pathname === "/admin/app.js") return send(script, "text/javascript; charset=utf-8");
  }
  if (!url.pathname.startsWith("/admin/api/")) return send("not found", "text/plain", 404);
  const route = url.pathname.slice("/admin/api/".length);
  // Writes need the custom header, which other sites can't send.
  if (req.method !== "GET" && req.headers.get("x-breezy") !== "1") return json({ error: "bad request" }, 400);
  const body: any = req.method === "POST" ? await req.json().catch(() => ({})) : {};

  if (route === "login" && req.method === "POST") {
    attempts = attempts.filter((t) => now() - t < 60_000);
    if (attempts.length >= 5) return json({ error: "too many tries, wait a minute" }, 429);
    attempts.push(now());
    const want = app.store.get<string>("admin:code");
    if (!want || sha(String(body.code ?? "").trim()) !== want) return json({ error: "wrong or expired code" }, 401);
    app.store.del("admin:code");
    const token = randomBytes(32).toString("hex");
    app.store.put(`admin:session:${sha(token)}`, true, 60 * 60_000);
    app.store.audit(app.config.ownerId, "admin_login");
    return json({ ok: true }, 200, { "set-cookie": `breezy_admin=${token}; Path=/admin; Max-Age=3600; HttpOnly; Secure; SameSite=Strict` });
  }
  if (!session(app, req)) return json({ error: "signed out" }, 401);

  switch (`${req.method} ${route}`) {
    case "GET overview": return json(await overview(app));
    case "GET turns": return json(await turns(app));
    case "GET people": return json(await people(app));
    case "GET system": return json(system(app));
    case "GET skills": return json({ proposals:suggestions(app), skills: skills(app), builtins: guides.map(({ name, about, body }) => ({ name, about, body })) });
    case "POST skills": {
      const name = String(body.name ?? "").trim().toLowerCase();
      if(body.op==="dismiss" && /^flow-[a-f0-9]+$/.test(name)){app.store.put("dismiss:"+name,true,30*DAY); return json({ok:true})}
      if (body.op === "delete") return json({ ok: deleteSkill(app, app.config.ownerId, name) });
      const error = saveSkill(app, app.config.ownerId, name, String(body.about ?? ""), String(body.body ?? ""));
      return error ? json({ error }, 400) : json({ ok: true });
    }
    case "GET memory": {
      const q = (url.searchParams.get("q") ?? "").trim();
      const rows = app.store.all<Fact>("SELECT id, kind, subject, body, status, scope, channel, created, updated, evidence FROM facts WHERE user = ? ORDER BY status, updated DESC LIMIT 200", app.config.ownerId)
        .filter((f) => !q || `${f.body} ${f.subject} ${f.kind}`.toLowerCase().includes(q.toLowerCase()));
      const others = app.store.one<{ users: number; facts: number }>("SELECT count(DISTINCT user) users, count(*) facts FROM facts WHERE user != ?", app.config.ownerId);
      return json({ facts: rows, others });
    }
    case "POST memory": {
      const f = app.store.one<Fact>("SELECT * FROM facts WHERE id = ? AND user = ?", String(body.id ?? ""), app.config.ownerId);
      if (body.op === "delete" && f) app.store.dropFact(f.id);
      else if (body.op === "edit" && f && typeof body.body === "string") {
        const next = addFact(app, { ...f, body: body.body, kind: "correction", evidence: JSON.stringify([f.id]) });
        if (next && next.id !== f.id) supersede(app, f.id, next.id);
      } else if (body.op === "add" && typeof body.body === "string") {
        addFact(app, { user: app.config.ownerId, scope: "user", channel: "dashboard", thread: "dashboard", private: 1, body: body.body, kind: "fact" });
      } else return json({ error: "no such memory" }, 404);
      return json({ ok: true });
    }
    case "GET work": {
      const owner = app.config.ownerId;
      const runs = app.store.all<{ schedule: string; at: number; ok: number; note: string }>("SELECT schedule, at, ok, note FROM runs ORDER BY at DESC LIMIT 400");
      const schedules = app.store.all<any>("SELECT id, kind, user, channel, prompt, next, status, failures FROM schedules WHERE status != 'done' ORDER BY next LIMIT 100")
        .map((s) => ({ ...s, prompt: s.user === owner ? s.prompt : null, runs: runs.filter((r) => r.schedule === s.id).slice(0, 12).map((r) => ({ at: r.at, ok: !!r.ok, note: s.user === owner ? r.note : "" })) }));
      const jobs = app.store.all<any>("SELECT id, user, channel, status, goal, steps, result, updated FROM jobs ORDER BY updated DESC LIMIT 50")
        .map((j) => (j.user === owner ? { ...j, steps: JSON.parse(j.steps || "[]"), result: j.result?.slice(0, 4000) ?? null } : { ...j, goal: null, steps: [], result: null }));
      const waiting = app.store.all<any>("SELECT kind, user, expires FROM confirmations WHERE used = 0 AND expires > ? ORDER BY expires LIMIT 20", now());
      return json({ schedules, jobs, waiting, names: await names(app, [...schedules, ...jobs, ...waiting].flatMap((x) => [x.user, x.channel])) });
    }
    case "POST work": {
      const table = body.type === "job" ? "jobs" : "schedules";
      const owner = app.config.ownerId;
      if (table === "jobs") {
        if (body.op === "cancel") app.store.run("UPDATE jobs SET status = 'cancelled', updated = ? WHERE id = ?", now(), body.id);
        if(body.op==="pause")app.store.run("UPDATE jobs SET status='paused',updated=? WHERE id=? AND user=? AND status IN ('queued','running')",now(),body.id,owner);
        if (body.op === "resume") app.store.run("UPDATE jobs SET status = 'queued', updated = ? WHERE id = ? AND user = ? AND status IN ('paused','interrupted','failed')", now(), body.id, owner);
      } else {
        if (body.op === "cancel") app.store.run("UPDATE schedules SET status = 'done' WHERE id = ?", body.id);
        if (body.op === "pause") app.store.run("UPDATE schedules SET status = 'paused' WHERE id = ?", body.id);
        if (body.op === "resume") app.store.run("UPDATE schedules SET status = 'active', failures = 0, next = max(next, ?) WHERE id = ?", now() + 60_000, body.id);
      }
      app.store.audit(owner, `dashboard_${body.op}`, `${table} ${body.id}`);
      return json({ ok: true });
    }
    case "GET controls": return json({
      release:releaseState(), autoRelease:!app.store.get("release:off"), improve:!app.store.get("learning:release:off"),
      paused: !!app.store.get("paused"), autoFix: !app.store.get("auto_fix:off"),
      features: Object.entries(GROUPS).filter(([g]) => g !== "core").map(([id, about]) => ({ id, about, on: !app.store.get(`feature:off:${id}`), tools: ALL_TOOLS.filter((t) => t.group === id).map((t) => t.name) })),
      limits: ["total", "images", ...Object.keys(FEATURE_DEFAULTS).map((f) => `feature:${f}`)].map((scope) => ({ scope, limit: app.budget.limit(scope), spent: app.budget.spent(scope) })),
      quiet: app.store.get("quiet"), footer: !app.store.get("footer:off"),
      integrations: {
        openai: !!app.config.openaiKey, github: !!app.config.githubToken, githubSignIn: !!(app.config.githubClientId && app.config.credentialsKey),
        instabox: !!(app.config.instaboxKey && app.config.instaboxMachine), agentmail: !!(app.config.agentmailKey && app.config.agentmailInbox), privateSearch: !!app.config.ownerSearchToken,
      },
    });
    case "POST controls": {
      const owner = app.config.ownerId;
      if (typeof body.paused === "boolean") { if (body.paused) app.store.put("paused", true); else app.store.del("paused"); }
      if (typeof body.footer === "boolean") { if (body.footer) app.store.del("footer:off"); else app.store.put("footer:off", true); }
      if (body.quiet === null) app.store.del("quiet");
      else if (Array.isArray(body.quiet) && body.quiet.length === 2 && body.quiet.every((h: any) => Number.isInteger(h) && h >= 0 && h < 24) && body.quiet[0] !== body.quiet[1]) app.store.put("quiet", body.quiet);
      if (typeof body.ban === "string" && /^[UW][A-Z0-9]+$/.test(body.ban) && body.ban !== app.config.ownerId) ban(app, app.config.ownerId, body.ban, String(body.length ?? "1d"));
      if (typeof body.unban === "string" && /^[UW][A-Z0-9]+$/.test(body.unban)) unban(app, app.config.ownerId, body.unban);
      for(const [flag,key] of [["autoRelease","release:off"],["improve","learning:release:off"]] as const){
        if(typeof body[flag]==="boolean"){if(body[flag])app.store.del(key);else {app.store.put(key,true);if(flag==="autoRelease")app.store.del("release:request")}
        app.store.audit(owner,flag,body[flag]?"on":"off")}
      }
      if (typeof body.autoFix === "boolean") { if (body.autoFix) app.store.del("auto_fix:off"); else app.store.put("auto_fix:off", true); }
      if (typeof body.feature === "string" && body.feature in GROUPS) { if (body.on) app.store.del(`feature:off:${body.feature}`); else app.store.put(`feature:off:${body.feature}`, true); }
      if (typeof body.scope === "string" && /^(total|images|feature:[a-z]+|user:[UW][A-Z0-9]+)$/.test(body.scope)) {
        const max = body.scope === "total" ? LIMIT - BUFFER : body.scope === "images" ? IMAGE_BUDGET : LIMIT;
        app.budget.setLimit(body.scope, typeof body.limit === "number" ? Math.min(max, body.limit) : null);
      }
      app.store.audit(owner, "dashboard_controls", JSON.stringify(body));
      return json({ ok: true });
    }
    case "GET activity": {
      const audit = app.store.all<any>("SELECT at, user, action, detail FROM audit ORDER BY at DESC LIMIT 100");
      return json({ audit, calls: app.store.all("SELECT at, model, feature, input, cached, output, cost, ms, ok FROM usage ORDER BY at DESC LIMIT 80"), names: await names(app, audit.map((a) => a.user)) });
    }
    case "POST logout": {
      const token = /breezy_admin=([a-f0-9]{64})/.exec(req.headers.get("cookie") ?? "")?.[1];
      if (token) app.store.del(`admin:session:${sha(token)}`);
      return json({ ok: true }, 200, { "set-cookie": "breezy_admin=; Path=/admin; Max-Age=0; HttpOnly; Secure; SameSite=Strict" });
    }
    default: return json({ error: "not found" }, 404);
  }
}
