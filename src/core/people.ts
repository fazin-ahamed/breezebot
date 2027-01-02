// Consent, member profiles and bans.
import { now } from "../store";
import type { App } from "./turn";

export type Consent = "allowed" | "denied" | null;
export const consent = (app: App, user: string): Consent =>
  app.store.one<{ status: Consent }>("SELECT status FROM consent WHERE user = ?", user)?.status ?? null;
export function setConsent(app: App, user: string, allow: boolean) {
  app.store.run("INSERT INTO consent(user, status, at) VALUES(?, ?, ?) ON CONFLICT(user) DO UPDATE SET status = excluded.status, at = excluded.at",
    user, allow ? "allowed" : "denied", now());
  app.store.audit(user, allow ? "opt_in" : "opt_out");
  if (!allow) {
    app.store.del(`style:${user}`);
    for (const f of app.store.all<{ id: string }>("SELECT id FROM facts WHERE user = ?", user)) app.store.dropFact(f.id);
    app.store.run("UPDATE schedules SET status = 'done' WHERE user = ?", user);
    app.store.run("DELETE FROM kv WHERE key IN (SELECT \'checkpoint:\' || id FROM jobs WHERE user=?)",user);
    app.store.run("DELETE FROM jobs WHERE user = ?", user);
  }
}

export interface Member { id: string; name: string; realName: string; title: string; tz: string; statusText: string; statusEmoji: string; pronouns: string; isBot: boolean; deleted: boolean; external: boolean }

export async function member(app: App, user: string): Promise<Member> {
  const cached = app.store.get<Member>(`member:${user}`);
  if (cached) return cached;
  const { user: u } = await app.slack.call("users.info", { user });
  const p = u.profile ?? {};
  const m: Member = {
    id: u.id, name: p.display_name || u.real_name || u.name, realName: u.real_name ?? u.name, title: p.title ?? "", tz: u.tz ?? "",
    statusText: p.status_text ?? "", statusEmoji: p.status_emoji ?? "", pronouns: p.pronouns ?? "",
    isBot: !!u.is_bot, deleted: !!u.deleted, external: !!(u.is_stranger || (u.team_id && app.config.teamId && u.team_id !== app.config.teamId)),
  };
  app.store.put(`member:${user}`, m, 60 * 60_000);
  return m;
}
export const memberName = async (app: App, user: string) => {
  try { return (await member(app, user)).name; } catch { return user; }
};

export interface Ban { until: number | null; reason: string; by: string }
export const duration = (text: string): number | null => {
  const m = /^(\d{1,4})(m|h|d|w)$/.exec(text);
  return m ? Number(m[1]) * { m: 60_000, h: 3_600_000, d: 86_400_000, w: 604_800_000 }[m[2] as "m"] : null;
};
export function ban(app: App, by: string, target: string, length = "1h", reason = ""): Ban {
  const b: Ban = { until: length === "perm" ? null : now() + (duration(length) ?? 3_600_000), reason: reason.slice(0, 200), by };
  app.store.put(`ban:${target}`, b);
  app.store.audit(by, "ban", `${target} ${length}`);
  return b;
}
export function unban(app: App, by: string, target: string) {
  app.store.del(`ban:${target}`);
  app.store.audit(by, "unban", target);
}
export const bans = (app: App) => app.store.all<{ key: string; value: string }>("SELECT key, value FROM kv WHERE key LIKE 'ban:%'")
  .map((r) => ({ user: r.key.slice(4), ...(JSON.parse(r.value) as Ban) })).filter((b) => b.until === null || b.until > now());
export function banned(app: App, user: string): Ban | null {
  if (user === app.config.ownerId) return null;
  const b = app.store.get<Ban>(`ban:${user}`);
  return b && (b.until === null || b.until > now()) ? b : null;
}
