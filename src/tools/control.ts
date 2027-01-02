// Background jobs and owner controls.
import {changeJob} from "../core/work";
import { z } from "zod";
import { ban, bans, unban } from "../core/people";
import { logModeration } from "../core/modlog";
import { replyThread } from "../core/turn";
import { id, now } from "../store";
import { cut } from "../slack/text";
import { GROUPS, type Def } from "./common";

export const controlTools: Def[] = [
  {
    name: "background_job", group: "jobs",
    description: "Start, list, show, pause, steer with an updated goal, resume or cancel longer research that runs in the background and posts the result here when done. Only for work that needs many steps.",
    input: z.object({ op: z.enum(["start", "list", "show", "cancel","pause","resume","steer"]), goal: z.string().max(2000).optional(), id: z.string().optional() }),
    run: async (a, ctx) => {
      const { app, turn } = ctx;
      if (a.op === "start") {
        if (!a.goal?.trim()) return { error: "what should i research?" };
        const open = app.store.one<{ n: number }>("SELECT count(*) n FROM jobs WHERE user = ? AND status IN ('queued','running','paused','interrupted')", turn.user)!.n;
        if (open >= 3) return { error: "you have 3 jobs going already" };
        if (!turn.isOwner) {
          const today = app.store.one<{ n: number }>("SELECT count(*) n FROM jobs WHERE user = ? AND created > ?", turn.user, now() - 86_400_000)!.n;
          if (today >= 2) return { error: "two background jobs a day each" };
        }
        if (!/\b(background|deep dive|deep research|take your time|when (?:it.s |you.re )?done|report back|delegate|research (?:this|that|it))\b/i.test(turn.text)) return { error: "use the inline research tool instead" };
        const jid = id().slice(0, 8);
        app.store.run("INSERT INTO jobs(id, user, channel, thread, goal, status, created, updated) VALUES(?,?,?,?,?, 'queued', ?, ?)", jid, turn.user, turn.channel, replyThread(turn) ?? turn.ts, a.goal, now(), now());
        return { started: jid, note: "result gets posted here" };
      }
      // A job can only be inspected in the originating conversation.
      const scope = [turn.user, turn.channel, turn.threadTs ?? (turn.isDM ? "" : turn.ts)];
      const filter = "user = ? AND channel = ? AND (thread = ? OR ? = 1)";
      const params = [...scope, Number(turn.isDM && !turn.threadTs)];
      if(["pause","resume","steer"].includes(a.op)) return {status:changeJob(app,turn.user,turn.channel,turn.threadTs,a.op,a.id,a.goal)??"no such job here"};
      if (a.op === "cancel") return { cancelled: app.store.run("UPDATE jobs SET status = 'cancelled', updated = ? WHERE id = ? AND "+filter+" AND status IN ('queued','running','paused','interrupted')", now(), a.id ?? "", ...params).changes > 0 };
      if (a.op === "show") {
        const j = app.store.one<any>("SELECT * FROM jobs WHERE id = ? AND "+filter, a.id ?? "", ...params);
        return j ? { goal: j.goal, status: j.status, steps: JSON.parse(j.steps), result: j.result && cut(j.result, 4000) } : { error: "no such job of yours" };
      }
      return app.store.all<any>("SELECT id, goal, status FROM jobs WHERE "+filter+" ORDER BY created DESC LIMIT 10", ...params).map((j) => ({ ...j, goal: cut(j.goal, 100) }));
    },
  },
  {
    name: "owner_controls", group: "moderation", owner: true,
    description: "Owner: ban/unban a member (duration like 1h, 7d, perm), set a member's monthly AI limit in cents, turn a feature group off/on for members, turn automatic self-fix PRs off/on, pause/resume Breezy, set quiet hours for scheduled posts (like 22-07 Dubai, or off), show recent audit log.",
    input: z.object({ op: z.enum(["ban", "unban", "bans", "limit", "feature_off", "feature_on", "auto_fix_off", "auto_fix_on", "pause", "resume", "quiet_hours", "audit"]), hours: z.string().optional(), user: z.string().optional(), duration: z.string().optional(), reason: z.string().max(200).optional(), cents: z.number().int().min(0).optional(), feature: z.string().optional() }),
    run: async (a, ctx) => {
      const { app, turn } = ctx;
      const target = a.user?.match(/[UW][A-Z0-9]{6,}/)?.[0];
      app.store.audit(turn.user, `owner_${a.op}`, target ?? a.feature ?? "");
      switch (a.op) {
        case "ban": {
          if (!target || target === app.config.ownerId) return { error: "tag someone else" };
          const b = ban(app, turn.user, target, a.duration ?? "1h", a.reason ?? "");
          await logModeration(app, `banned <@${target}> ${b.until ? `for ${a.duration ?? "1h"}` : "permanently"}${b.reason ? `: ${b.reason}` : ""}`);
          return { banned: target, until: b.until ?? "permanently" };
        }
        case "unban": if (!target) return { error: "tag someone" }; unban(app, turn.user, target); await logModeration(app, `unbanned <@${target}>`); return { unbanned: target };
        case "bans": return bans(app);
        case "limit": if (!target || a.cents === undefined) return { error: "tag someone and give cents" }; app.budget.setLimit(`user:${target}`, a.cents * 10_000); return { limit_cents: a.cents };
        case "feature_off": case "feature_on": {
          if (!a.feature || !(a.feature in GROUPS)) return { error: `features: ${Object.keys(GROUPS).join(", ")}` };
          if (a.op === "feature_off") app.store.put(`feature:off:${a.feature}`, true); else app.store.del(`feature:off:${a.feature}`);
          return { [a.feature]: a.op === "feature_off" ? "off for members" : "on" };
        }
        case "quiet_hours": {
          if (a.hours === "off") { app.store.del("quiet"); return { quiet_hours: "off" }; }
          const m = /^(\d{1,2})-(\d{1,2})$/.exec(a.hours ?? "");
          if (!m || Number(m[1]) > 23 || Number(m[2]) > 23 || m[1] === m[2]) return { error: "give hours like 22-07, or off" };
          app.store.put("quiet", [Number(m[1]), Number(m[2])]);
          return { quiet_hours: `${a.hours} Dubai time` };
        }
        case "auto_fix_off": app.store.put("auto_fix:off", true); return { auto_fix: "off" };
        case "auto_fix_on": app.store.del("auto_fix:off"); return { auto_fix: "on" };
        case "pause": app.store.put("paused", true); return { paused: true };
        case "resume": app.store.del("paused"); return { paused: false };
        case "audit": return app.store.all("SELECT at, user, action, detail FROM audit ORDER BY at DESC LIMIT 20");
      }
    },
  },
];
