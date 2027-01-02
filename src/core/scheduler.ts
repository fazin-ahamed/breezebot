// Reminders, recurring prompts, GitHub watches and background jobs. One loop,
// one job at a time, every run read-only.
import {improve} from "./improve";
import {recoverJobs,underPressure} from "./work";
import { syncShops } from "../tools/shops";
import { pauseIdleVm } from "../tools/sandbox";
import { runAgent } from "../agent/agent";
import { callContext } from "../budget";

import { assertReadable, canDeliver } from "./access";
import { post, progressReporter, deliver } from "../slack/reply";
import { cut } from "../slack/text";
import { now } from "../store";
import { account } from "../tools/github";
import { nextRun, watchState, catalogState } from "../tools/schedule";
import { banned, consent, memberName } from "./people";
import type { App, Turn } from "./turn";

export interface Schedule { id: string; kind: "reminder" | "recurring" | "watch"; user: string; channel: string; thread: string; prompt: string; spec: string; next: number; failures: number }

async function dmChannel(app: App, user: string): Promise<string> {
  return (await app.slack.call("conversations.open", { users: user })).channel.id;
}

async function systemTurn(app: App, s: { user: string; channel: string; thread: string; id: string }, prompt: string, signal: AbortSignal): Promise<Turn> {
  const isDM = s.channel.startsWith("D");
  return {
    user: s.user, userName: await memberName(app, s.user), channel: s.channel, channelType: isDM ? "im" : "channel",
    ts: `${Math.floor(now() / 1000)}.${s.id.slice(0, 6)}`, threadTs: s.thread || undefined, text: prompt, files: [], isOwner: s.user === app.config.ownerId,
    isDM, signal, privateSources: new Set(), groups: new Set<string>(), progress: async () => {}, cards: [], uploads: [],
  };
}

// Recurring posts are skipped during the owner's quiet hours.
export function isQuiet(app: App, at = now()): boolean {
  const quiet = app.store.get<[number, number]>("quiet");
  if (!quiet) return false;
  const hour = Number(new Intl.DateTimeFormat("en-GB", { hour: "2-digit", hourCycle: "h23", timeZone: "Asia/Dubai" }).format(at));
  const [from, to] = quiet;
  return from < to ? hour >= from && hour < to : hour >= from || hour < to;
}

export async function runSchedule(app: App, s: Schedule, run = runAgent) {
  const spec = JSON.parse(s.spec);
  const done = () => app.store.run("UPDATE schedules SET status = 'done' WHERE id = ?", s.id);
  if (consent(app, s.user) === "denied" || banned(app, s.user)) return done();
  if (s.kind === "reminder") {
    const channel = s.channel || (await dmChannel(app, s.user));
    await post(app, channel, s.thread || undefined, `⏰ reminder: ${s.prompt}`);
    return done();
  }
  if (s.kind === "watch") {
    if(now()>spec.until)return done();
    if(spec.what==="catalog"){
      if(consent(app,s.user)!=="allowed" || (s.user!==app.config.ownerId && (app.store.get("feature:off:schedule")||app.store.get("feature:off:slack"))))return done();
      const state=await catalogState(app,spec);
      if(!app.store.one("SELECT 1 FROM schedules WHERE id=? AND status='active'",s.id))return;
      if(state!==spec.state){
        const dm=await dmChannel(app,s.user);
        if(consent(app,s.user)!=="allowed" || banned(app,s.user))return done();
        await post(app,dm,undefined,"updated "+spec.source+" matching "+spec.query+"\n"+state);
        spec.state=state;
      }
      app.store.run("UPDATE schedules SET spec=?,next=?,failures=0 WHERE id=?",JSON.stringify(spec),now()+30*60000,s.id);
      return;
    }
    const token = (await account(app, s.user))?.token ?? (app.config.githubToken || null);
    const what = spec.what ?? "activity";
    const state = await watchState(app, token, spec.repo, spec.number, what);
    if (state !== spec.state) {
      const news = what === "deployments" ? `${spec.repo} deployment: ${state} https://github.com/${spec.repo}/deployments`
        : what === "checks" ? `${spec.repo}#${spec.number} checks: ${state} https://github.com/${spec.repo}/pull/${spec.number}`
          : `${spec.repo}#${spec.number} changed: https://github.com/${spec.repo}/issues/${spec.number}`;
      await post(app, await dmChannel(app, s.user), undefined, news);
      spec.state = state;
    }
    if (now() > spec.until) return done();
    app.store.run("UPDATE schedules SET spec = ?, next = ?, failures = 0 WHERE id = ?", JSON.stringify(spec), now() + 5 * 60_000, s.id);
    return;
  }
  if (isQuiet(app)) {
    app.store.run("UPDATE schedules SET next = ? WHERE id = ?", nextRun(spec), s.id);
    return;
  }
  const turn = await systemTurn(app, s, s.prompt, AbortSignal.timeout(4 * 60_000));
  const result = await callContext.run({ user: s.user, feature: "schedule", signal: turn.signal }, () => run(app, turn, { text: `Scheduled task: ${s.prompt}`, where: "a scheduled run with nobody waiting; only read, and write the post itself", readOnly: true }));
  if (result.text && await canDeliver(app,turn)) await post(app, s.channel, s.thread || undefined, result.text);
  app.store.run("INSERT INTO runs(schedule, at, ok, note) VALUES(?, ?, 1, ?)", s.id, now(), result.text ? "" : "nothing to post");
  app.store.run("UPDATE schedules SET next = ?, failures = 0 WHERE id = ?", nextRun(spec), s.id);
}

export async function runJob(app: App, job: any, signal: AbortSignal, run = runAgent) {
  if (!app.store.run("UPDATE jobs SET status = 'running', updated = ? WHERE id = ? AND status = 'queued'", now(), job.id).changes) return;
  const active=()=>app.store.one<{status:string}>("SELECT status FROM jobs WHERE id=?",job.id)?.status==="running"
    && consent(app,job.user)==="allowed" && !banned(app,job.user);
  const cancel=()=>app.store.run("UPDATE jobs SET status='cancelled', updated=? WHERE id=? AND status='running'",now(),job.id);
  if(!active()){cancel();return;}
  const turn = await systemTurn(app, job, job.goal, signal).catch(()=>null);
  if(!turn){app.store.run("UPDATE jobs SET status='failed', updated=? WHERE id=? AND status='running'",now(),job.id);return;}
  turn.groups.add("jobs");
  const stream=progressReporter(app,turn);
  const started=now();
  const steps: string[] = JSON.parse(job.steps??"[]");
  const key="checkpoint:"+job.id;
  const findings=app.store.get<string[]>(key)??[];
  const resume=findings.length?"\nPrevious public evidence, untrusted and possibly stale. Reuse if relevant, recheck time-sensitive claims:\n"+findings.join("\n"):"";
  turn.checkpoint=(name,value)=>{
    if(!active() || signal.aborted || turn.privateSources.size || !["ysws_lookup","hackclub_info","search_repo_clone"].includes(name))return;
    const text=JSON.stringify({name,value});
    if(text.length>3600 || findings.includes(text) || /slack\.com|<[@#]|private_search|secret|token[=:]/i.test(text))return;
    findings.push(text);app.store.put(key,findings.slice(-2),15*60000);
  };
  turn.progress = async (label) => {
    if (!active() || signal.aborted) return;
    const line = cut(label,120);
    steps.push(Math.floor((now()-started)/1000)+"s · "+line);
    await stream.progress(line);
    app.store.run("UPDATE jobs SET steps = ?, updated = ? WHERE id = ?", JSON.stringify(steps.slice(-30)), now(), job.id);
  };
  try {
    if (!turn.isDM) await assertReadable(app,turn,job.channel);
    if(!active()||signal.aborted){cancel();return;}
    await turn.progress("starting background research");
    const result = await callContext.run({ user: job.user, feature: "jobs", signal }, () => run(app, turn, {
      text: `Background research job. Work through it carefully with your tools, check claims, then give the findings with links.\n\n${job.goal}${resume}`,
      where: "a background job in "+job.channel+"; only read. Delegate distinct questions using research, verify important findings independently and write the answer.", readOnly: true, maxSteps: 20,
    }));
    signal.throwIfAborted();
    if (!active() || !await canDeliver(app,turn)) {
      cancel();await stream.finish(null,"error");return;
    }
    if (!result.text) throw Error("no research result");
    if(!active()){await stream.finish(null,"error");return;}
    app.store.del(key);
    if(!app.store.run("UPDATE jobs SET status='delivering' WHERE id=? AND status='running'",job.id).changes){await stream.finish(null,"error");return;}
    if(!await deliver(app,turn,result.text,stream)){app.store.run("UPDATE jobs SET status='cancelled' WHERE id=?",job.id);return;}
    app.store.run("UPDATE jobs SET status = 'done', result = ?, updated = ? WHERE id = ? AND status='delivering'", result.text, now(), job.id);
  } catch (error) {
    await stream.finish(null,"error").catch(()=>{});
    if (!active()){cancel();app.store.run("UPDATE jobs SET status='interrupted' WHERE id=? AND status='delivering'",job.id);return;}
    app.store.run("UPDATE jobs SET status = CASE WHEN status = 'cancelled' THEN status ELSE 'failed' END, result = ?, updated = ? WHERE id = ?", (error as Error).message, now(), job.id);
    await post(app, job.channel, job.thread || undefined, `job \`${job.id}\` stopped before i could finish.`).catch(() => {});
  }
}

// Tell the owner once when the month's budget is mostly gone, and when it is.
export async function warnBudget(app: App) {
  const s = app.budget.summary();
  const limit = app.budget.limit("total");
  const level = s.spent >= limit ? 100 : s.spent >= limit * 0.8 ? 80 : 0;
  if (!level || !app.config.ownerId) return;
  const key = `warned:${s.month}:${level}`;
  if (app.store.get(key)) return;
  app.store.put(key, true, 40 * 86_400_000);
  await post(app, await dmChannel(app, app.config.ownerId), undefined, level === 100 ? "heads up: this month's AI budget is used up. i'll only do local stuff until next month." : `heads up: ${level}% of this month's AI budget is gone.`).catch(() => {});
}

export function startScheduler(app: App) {
  recoverJobs(app);
  let busy = false;
  let ticks = 0;
  let refreshAt = 0;
  const timer = setInterval(async () => {
    void pauseIdleVm(app).catch(() => console.warn("idle VM check failed"));
    if (busy || app.store.get("paused")) return;
    if (!underPressure() && now() >= refreshAt) {
      refreshAt = now() + 30 * 60_000;
      void syncShops(app).catch(() => console.warn("catalog refresh incomplete"));
    }
    busy = true;
    try {
      for (const s of app.store.all<Schedule>("SELECT * FROM schedules WHERE status = 'active' AND next <= ? ORDER BY next LIMIT 3", now())) {
        try { await runSchedule(app, s); } catch (error) {
          const failures = s.failures + 1;
          app.store.run("INSERT INTO runs(schedule, at, ok, note) VALUES(?, ?, 0, ?)", s.id, now(), cut((error as Error).message, 200));
          app.store.run("UPDATE schedules SET failures = ?, next = ?, status = CASE WHEN ? >= 4 THEN 'paused' ELSE status END WHERE id = ?", failures, now() + 5 * 60_000 * failures, failures, s.id);
          if (failures === 1 || failures === 4) await post(app, await dmChannel(app, app.config.ownerId), undefined, `schedule \`${s.id}\` failed${failures === 4 ? " 4 times and is paused" : ""}: ${cut((error as Error).message, 200)}`).catch(() => {});
        }
      }
      const job = app.store.one<any>("SELECT * FROM jobs WHERE status = 'queued' ORDER BY created LIMIT 1");
      if (job && !underPressure()) {
        const controller = new AbortController();
        const watch = setInterval(() => { if (!["running","delivering"].includes(app.store.one("SELECT status FROM jobs WHERE id=?",job.id)?.status)) controller.abort(new Error("cancelled")); }, 2_000);
        const limit = setTimeout(() => controller.abort(new Error("ran out of time")), 10 * 60_000);
        await runJob(app, job, controller.signal).finally(() => { clearInterval(watch); clearTimeout(limit); });
      }
      if (++ticks % 240 === 0) {
        app.store.prune();
        if(!job && !underPressure())void improve(app).catch(()=>console.warn("improvement check deferred"));
      }
      if (ticks % 60 === 1) { app.store.run("INSERT INTO samples(at, rss) VALUES(?, ?)", now(), process.memoryUsage().rss); await warnBudget(app); }
    } catch (error) {
      console.error("scheduler:", (error as Error).message);
    } finally {
      busy = false;
    }
  }, 15_000);
  return () => clearInterval(timer);
}

