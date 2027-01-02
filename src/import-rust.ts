// Carries consent, notes, bans, reminders and schedules over from the Rust bot's
// state.db. The old file is opened read-only. Only counts are printed.
import { Database } from "bun:sqlite";
import { addFact, type Kind } from "./memory/facts";
import { Store } from "./store";

const KINDS = new Set(["preference", "decision", "deadline", "blocker", "next", "verified", "correction", "open", "fact", "observation"]);
const kindOf = (k: unknown, fallback: Kind): Kind => (typeof k === "string" && KINDS.has(k) ? (k as Kind) : fallback);

export function importRust(oldPath: string, store: Store) {
  const old = new Database(oldPath, { readonly: true });
  const rows = (glob: string) =>
    (old.query("SELECT key, value, expires FROM state WHERE key GLOB ? AND expires > ?").all(glob, Math.floor(Date.now() / 1000)) as
      { key: string; value: string; expires: number }[]).flatMap((r) => {
        try { return [{ parts: r.key.split(":"), value: JSON.parse(r.value), expires: r.expires * 1000 }]; } catch { return []; }
      });
  const app = { store } as any;
  const count = { consent: 0, notes: 0, bans: 0, reminders: 0, schedules: 0, skipped: 0 };
  // Rust keeps "forever" as a huge timestamp.
  const until = (ms: number) => (ms > Date.now() + 10 * 365 * 86_400_000 ? null : ms);

  store.tx(() => {
    const left = new Set(rows("member:*").filter((r) => r.value === false).map((r) => r.parts[1]!));
    const put = (user: string, status: string) => {
      count.consent += store.run("INSERT OR IGNORE INTO consent(user, status, at) VALUES(?, ?, ?)", user, status, Date.now()).changes;
    };
    for (const user of left) put(user, "denied");
    for (const r of rows("permission:*")) if (r.value === true && !left.has(r.parts[2]!)) put(r.parts[2]!, "allowed");
    for (const r of rows("learning:*")) if (r.value === false) store.put(`learning:off:${r.parts[1]}`, true);

    for (const r of rows("memo:*")) {
      const user = r.parts[1]!;
      const text = r.value?.text;
      if (left.has(user) || typeof text !== "string") { count.skipped++; continue; }
      const kind = kindOf(r.value.kind, r.value.value ? "preference" : "fact");
      if (addFact(app, { user, scope: "user", channel: "", thread: "", private: 1, kind, body: text, expires: until(r.expires) })) count.notes++;
      else count.skipped++;
    }
    for (const r of rows("obs:*")) {
      const [, channel = "", thread = "", ts = "", user = ""] = r.parts;
      const body = r.value?.body;
      if (left.has(user) || typeof body !== "string") { count.skipped++; continue; }
      const personal = channel.startsWith("D");
      const fact = addFact(app, {
        user, scope: personal ? "user" : "channel", channel: personal ? "" : channel, thread, private: personal ? 1 : 0,
        kind: kindOf(r.value.kind, "observation"), body, ts, expires: until(r.expires),
      });
      if (fact) count.notes++; else count.skipped++;
    }
    for (const r of rows("ban:*")) {
      store.put(`ban:${r.parts[1]}`, { until: until(r.expires), reason: String(r.value?.reason ?? ""), by: String(r.value?.by ?? r.value?.user ?? "") });
      count.bans++;
    }

    const schedule = (id: string, kind: string, v: any, prompt: string, spec: object, next: number, status: string) =>
      store.run("INSERT OR IGNORE INTO schedules(id, kind, user, channel, thread, prompt, spec, next, status, created) VALUES(?,?,?,?,?,?,?,?,?,?)",
        id, kind, v.user, v.channel ?? "", v.thread && kind !== "reminder" ? v.thread : "", prompt, JSON.stringify(spec), next, status, Date.now()).changes;
    for (const r of rows("reminder:*")) {
      const v = r.value;
      if (!v?.user || !v.text || left.has(v.user)) { count.skipped++; continue; }
      count.reminders += schedule(String(v.id), "reminder", v, String(v.text), {}, Number(v.due) * 1000, "active");
    }
    for (const r of rows("task:*")) {
      const v = r.value;
      if (!v?.user || !v.prompt || v.paused || left.has(v.user)) { count.skipped++; continue; }
      const spec = v.cron ? { cron: v.cron, timezone: v.tz ?? "Asia/Dubai" } : { every_minutes: Math.max(15, Math.round(Number(v.interval) / 60)) };
      count.schedules += schedule(String(v.id), "recurring", v, String(v.prompt), spec, Number(v.due) * 1000, "active");
    }
  });
  old.close();
  return count;
}
