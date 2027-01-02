import { now, DAY } from "../store";
import type { App } from "./turn";
import { readFileSync } from "node:fs";

// Bound expensive model runs across threads, leave room for Slack receipts.
let active = 0;
const waiters = new Set<() => void>();
let sampled = 0,
  pressure = false;
export function underPressure() {
  if (now() - sampled > 1000) {
    sampled = now();
    try {
      const path = readFileSync("/proc/self/cgroup", "utf8").split("0::")[1]!.trim();
      const root = "/sys/fs/cgroup" + path;
      pressure =
        Number(readFileSync(root + "/memory.current", "utf8")) > Number(readFileSync(root + "/memory.max", "utf8")) * 0.8;
    } catch {
      pressure = process.memoryUsage().rss > 192 * 1048576;
    }
  }
  return pressure;
}
export async function admit(signal: AbortSignal) {
  while (active >= (underPressure() ? 1 : 3)) {
    signal.throwIfAborted();
    await new Promise<void>((resolve) => {
      const done = () => {
        waiters.delete(done);
        signal.removeEventListener("abort", done);
        resolve();
      };
      waiters.add(done);
      signal.addEventListener("abort", done, { once: true });
    });
  }
  signal.throwIfAborted();
  active++;
  return () => {
    active--;
    waiters.values().next().value?.();
  };
}
export function recoverJobs(app: App) {
  app.store.tx(() => {
    // A crash during delivery is ambiguous. Never replay an external send.
    app.store.run("UPDATE jobs SET status='interrupted' WHERE status='delivering'");
    for (const j of app.store.all("SELECT id,updated FROM jobs WHERE status='running'")) {
      const key = "recovered:" + j.id;
      const retry = now() - j.updated < 30 * 60000 && !app.store.get(key);
      app.store.run("UPDATE jobs SET status=? WHERE id=?", retry ? "queued" : "interrupted", j.id);
      if (retry) app.store.put(key, true, 7 * DAY);
    }
  });
}
export function changeJob(
  app: App,
  user: string,
  channel: string,
  thread: string | undefined,
  op: string,
  id?: string,
  instruction?: string,
) {
  const jobs = app.store.all(
    `SELECT * FROM jobs WHERE user=? AND channel=? AND (thread=? OR ?=1) AND (?='' OR id=?)
 AND status IN ('queued','running','paused','interrupted') ORDER BY created DESC LIMIT 2`,
    user,
    channel,
    thread ?? "",
    Number(!thread && channel.startsWith("D")),
    id ?? "",
    id ?? "",
  );
  if (jobs.length !== 1) return jobs.length ? "give the job id too." : null;
  const j = jobs[0];
  const status = op === "pause" ? "paused" : "queued";
  if (op === "resume" && !["paused", "interrupted"].includes(j.status)) return "already running or queued.";
  if (op === "steer" && !instruction?.trim()) return "what should i change?";
  const goal = op === "steer" ? j.goal + "\nUpdated request: " + instruction!.slice(0, 800) : j.goal;
  if (goal.length > 4000) return "that job is getting long. start a new one.";
  app.store.run("UPDATE jobs SET goal=?,status=?,updated=? WHERE id=?", goal, status, now(), j.id);
  return `job ${j.id} ${status}.`;
}
