import { z } from "zod";
import { joinPublicForRead, ownerToken, publicWorkspaceChannel } from "../core/access";
import { consent, member } from "../core/people";
import { readSlackFile } from "../slack/files";
import { cut, mentionsIn, messageLink, parseMessageLink } from "../slack/text";
import type { Ctx, Def } from "./common";
import { publicChannels, readable } from "./slack";

const roles = ["reviewer", "organizer", "maintainer", "mentor", "lead", "team"] as const;
const input = z.object({
  project: z
    .string()
    .trim()
    .max(64)
    .regex(/^(?:#?[a-z0-9][a-z0-9 _-]*|<#[CG][A-Z0-9]+(?:\|[^>]+)?>)$/i)
    .describe("Just the program name or Slack channel mention, without the role"),
  role: z.enum(roles),
});
export function wantsRoster(text: string) {
  return (
    /\b(reviewers?|organi[sz]ers?|maintainers?|mentors?|leads?|team|staff|roster|who (?:reviews|runs|organizes|maintains))\b/i.test(
      text,
    ) &&
    /\b(who|list|roster|find|identify|names of|compile|which people)\b/i.test(text) &&
    !/\b(github|pull request|repo|pr|code review|dm|email|remind|schedule|send|post to|in the background|who (?:can|wants to|should|could) (?:be|become))\b|<@/i.test(
      text,
    )
  );
}

const normalize = (s: string) =>
  s
    .toLowerCase()
    .replace(/[_ -]+/g, " ")
    .trim();
const channelId = /^[CG][A-Z0-9]{6,}$/;
type Source = { basis: string; link: string; date?: string };
type Candidate = { listed?: Source; self?: Source; contact?: Source; disputed?: boolean };

// Collect evidence locally. Only short, attributed findings go to the model.
async function lookup({ project, role }: z.infer<typeof input>, ctx: Ctx) {
  const { app, turn } = ctx;
  const { signal } = turn;
  const checked = new Set<string>(),
    gaps = new Set<string>();
  const host = "https://" + app.domain + ".slack.com";
  async function attempt<T>(label: string, fn: () => Promise<T>) {
    signal.throwIfAborted();
    try {
      const r = await fn();
      signal.throwIfAborted();
      checked.add(label);
      return r;
    } catch {
      signal.throwIfAborted();
      gaps.add(label);
      return undefined;
    }
  }
  const call = (method: string, args: Record<string, unknown>) => app.slack.call(method, args, { signal });
  // Search returns channels by permalink and can include Slack Connect. Resolve
  // each evidence source afresh, even if a cached directory says it is public.
  const channels = new Map<string, Promise<any>>();
  const evidenceChannels = new Set<string>();
  function publicInfo(id: string) {
    if (!channelId.test(id)) return;
    if (!channels.has(id))
      channels.set(
        id,
        call("conversations.info", { channel: id })
          .then(({ channel: c }) => publicWorkspaceChannel(c, id) ? c : null)
          .catch(() => {
            signal.throwIfAborted();
            gaps.add("channel checks");
            return null;
          }),
      );
    return channels.get(id);
  }
  const mention = project.match(/^<#([CG][A-Z0-9]+)/)?.[1];
  let home = mention ? await publicInfo(mention) : null;
  if (mention && !home) return { error: "couldn't verify a public project channel" };
  const name = normalize(home?.name ?? project.replace(/^#/, ""));
  if (name.length < 2 || !/^[a-z0-9 ]+$/.test(name)) return { error: "need a project name" };
  const slug = name.replaceAll(" ", "-");
  const topic = name.replaceAll(" ", "[ _-]+");
  const title = role === "organizer" ? "(?:organi[sz]er|org)" : role === "team" ? "(?:team|staff)" : role;
  const roleLabel = new RegExp(
    `\\b(?:${topic} (?:project |ship |lead |head )?${title}|${title} (?:at|for|of|on|@) #?${topic})\\b`,
    "i",
  );
  const negative =
    /\b(?:not|never|no longer|former|ex|previously|retired|was|used to|quit|stopped|left|applying|applied|hope|wish|aspiring|wannabe|onboarded|pending|if|when|want to|become|fake|joking|jk)\b|n['’]t\b|\?/i;
  const claim = new RegExp(
    `(?:^|[,.!;:\\n] *)\\s*(?:(?:hey|hi|hi there|yo|yeah|btw|actually|also) +)?(?:i(?:['’]?m| am) (?:now )?(?:an? |the )?(?:${topic} (?:ship |lead |head )?${title}|${title} (?:at|for|of|on|@) #?${topic})|${topic} ${title} here${role === "reviewer" ? "|i review (?:ships |projects )?(?:for|at|on|in) #?" + topic : ""})\\b`,
    "i",
  );
  const localClaim = new RegExp(
    `(?:^|[,.!;:\\n] *)\\s*(?:${title} here|i(?:['’]?m| am) (?:an? |the )?${title} (?:here|for this program))\\b`,
    "i",
  );
  const people = new Map<string, Candidate>();
  function person(id: string) {
    if (!/^[UW][A-Z0-9]{6,}$/.test(id) || id === app.botId || consent(app, id) === "denied") return;
    if (!people.has(id)) people.set(id, {});
    return people.get(id)!;
  }
  const token = turn.actionToken ? null : await ownerToken(app, turn).catch(() => null);
  const search = async (query: string, type: string) => {
    const r = await app.slack.call(
      "assistant.search.context",
      {
        query,
        channel_types: ["public_channel"],
        content_types: [type],
        limit: 20,
        include_bots: false,
        ...(turn.actionToken ? { action_token: turn.actionToken } : {}),
      },
      { signal, ...(token ? { token } : {}) },
    );
    return (r.results?.[type] ?? []) as any[];
  };
  const searchable = !!(turn.actionToken || token);
  const [directory, results] = await Promise.all([
    attempt(
      "workspace groups",
      async () => (await call("usergroups.list", { include_count: true, include_disabled: false })).usergroups as any[],
    ),
    !home && searchable ? attempt("public channels", () => search(slug, "channels")) : undefined,
  ]);
  if (!home) {
    const found = results?.find((c) => c.name === slug);
    const id =
      found?.channel_id ??
      found?.permalink?.match(/\/archives\/([CG][A-Z0-9]+)/)?.[1] ??
      (await attempt("joined channels", () => publicChannels(ctx)))?.find((c) => c.name === slug)?.id;
    if (id) home = await publicInfo(id);
    if (home?.name !== slug) home = null;
  }
  if (!home) gaps.add("project channel");
  else evidenceChannels.add(home.id);
  const groups = [];
  const groupRole = new RegExp(`^(?:${topic} (?:ship )?${title}s?|${title}s? (?:of |for )?${topic})$`);
  const staff = new RegExp(`^${topic} (?:orgs?|organi[sz]ers?|leads?|team(?: members)?|staff)$`);
  for (const g of directory ?? []) {
    if (
      !g.is_usergroup ||
      g.is_visible === false ||
      g.is_private ||
      g.is_external ||
      g.date_delete ||
      g.is_section ||
      (g.team_id && g.team_id !== app.config.teamId)
    )
      continue;
    const keys = [g.name, g.handle].filter(Boolean).map(normalize);
    const exact = keys.some((k) => groupRole.test(k));
    if (!exact && !keys.some((k) => staff.test(k))) continue;
    groups.push({ name: cut(g.name, 72), count: g.user_count, exact, id: g.id });
  }
  groups.sort((a, b) => Number(b.exact) - Number(a.exact) || Number(/team/i.test(a.name)) - Number(/team/i.test(b.name)));
  if (groups.length > 4) gaps.add("additional groups");
  for (const g of groups.slice(0, 4)) {
    const ids = await attempt(
      "group members",
      async () => (await call("usergroups.users.list", { usergroup: g.id })).users as string[],
    );
    for (const id of ids ?? []) {
      const p = person(id);
      if (p) p[g.exact ? "listed" : "contact"] ??= { basis: g.name, link: host + "/team/" + id };
    }
  }
  await turn.progress("checking public posts and profiles for " + name + " " + role + "s").catch(() => {});
  const post = (user: string, text: string, channel: string, ts: string, thread?: string) => {
    if (!/^\d{10}\.\d{6}$/.test(ts) || !text) return;
    const says = claim.exec(text) ?? (channel === home?.id ? localClaim.exec(text) : null);
    const conflict =
      /\b(?:i (?:was|left|quit|used to|stopped)|i['’]?m (?:not|no longer)|i am (?:not|no longer))\b/i.test(text) &&
      roleLabel.test(text);
    if (!says && !conflict) return;
    const p = person(user);
    if (!p) return;
    if (conflict) {
      p.disputed = true;
      evidenceChannels.add(channel);
    }
    if (
      !says ||
      /[“"`>]/.test(text) ||
      /\b(?:not anymore|no longer|stepped down|resigned|joking|jk|kidding|onboarded|pending|applicant|candidate|trainee|in training)\b/i.test(
        text,
      )
    )
      return;
    const clause = text.slice(says.index + says[0].length).split(/[.,!;\n(]/)[0]!;
    if (negative.test(clause) || /\b(?:said|says|quote|example|pretend|imagine|repeat)\b/i.test(text.slice(0, says.index)))
      return;
    evidenceChannels.add(channel);
    const date = new Date(Number(ts) * 1000).toISOString().slice(0, 10);
    if (!p.self || date > p.self.date!)
      p.self = { basis: "self-report", date, link: messageLink(app.domain, channel, ts, thread) };
  };
  if (searchable) {
    const queries = [
      `"${name} ${role} here"`,
      `"${name} ${role}"`,
      role === "reviewer" ? `"review for ${name}"` : `"${role} for ${name}"`,
    ];
    if (home) queries.push(`in:<#${home.id}> "${role} here"`);
    for (const q of queries) {
      const hits = await attempt("public message search", () => search(q, "messages"));
      if (!hits) break;
      for (const m of hits) {
        if (m.is_author_bot || !m.author_user_id || !m.content || !channelId.test(m.channel_id)) continue;
        if (
          !claim.test(m.content) &&
          !localClaim.test(m.content) &&
          !(/\b(?:i was|i left|i quit|i used to|i stopped|no longer|not)\b/i.test(m.content) && roleLabel.test(m.content))
        )
          continue;
        if (channels.size >= 12 && !channels.has(m.channel_id)) {
          gaps.add("additional channels");
          continue;
        }
        if (!(await publicInfo(m.channel_id))) continue;
        const link = parseMessageLink(m.permalink ?? "");
        post(m.author_user_id, m.content, m.channel_id, m.message_ts ?? link?.ts, link?.thread);
      }
    }
  } else gaps.add("workspace message search");
  // A channel can name a roster in a pinned post, topic or canvas. Require
  // an explicit label and actual Slack IDs. Free prose isn't a roster.
  if (home) {
    const label = new RegExp(`^(?:${topic} )?${title}s?\\s*(?:[:\\-]\\s*(.*))?$`, "i");
    function extract(text: string, source: Source) {
      let list = false;
      for (const line of text.split("\n")) {
        const plain = line.replaceAll("*", "").trim();
        if (!plain) continue;
        const heading = label.exec(plain);
        if (heading) list = true;
        if (!list) continue;
        const value = heading ? (heading[1] ?? "") : plain;
        if (value.replace(/<@[UW][A-Z0-9]+(?:\|[^>]*)?>/g, "").replace(/[\s,&•-]+|\band\b/g, "")) {
          list = false;
          continue;
        }
        for (const id of mentionsIn(value)) {
          const p = person(id);
          if (p) p.listed ??= source;
        }
      }
    }
    const channel = home.id;
    for (const field of [home.topic, home.purpose])
      if (field?.value && consent(app, field.creator ?? "") !== "denied")
        extract(field.value, { basis: "channel description", link: host + "/archives/" + channel });
    // Join only the exact project channel. Other search hits never trigger joins.
    if (home.is_member === false && !turn.readOnly) {
      const joined = await attempt("project channel membership", () => joinPublicForRead(app, turn, channel));
      if (joined) {
        channels.delete(channel);
        home = await publicInfo(channel);
        if (home?.name !== slug) return { error: "couldn't recheck the project channel" };
      }
    }
    if (home.is_member) {
      const pins = await attempt("pins", () => call("pins.list", { channel }));
      for (const item of pins?.items ?? []) {
        const m = item.message;
        if (!m?.text || !readable(ctx, m) || consent(app, m.user) === "denied") continue;
        extract(m.text, { basis: "pinned list", link: messageLink(app.domain, channel, m.ts, m.thread_ts) });
      }
      const history = await attempt("recent posts", () => call("conversations.history", { channel, limit: 100 }));
      for (const m of history?.messages ?? []) if (readable(ctx, m)) post(m.user, m.text, channel, m.ts, m.thread_ts);
    } else gaps.add("pins and direct history");
    const files = [
      ...new Set<string>(
        [home.properties?.canvas?.file_id, ...(home.properties?.tabs ?? []).map((t: any) => t.data?.file_id)].filter((id) =>
          /^F[A-Z0-9]+$/.test(id),
        ),
      ),
    ];
    if (files.length > 3) gaps.add("additional canvases");
    for (const id of files.slice(0, 3)) {
      if (!turn.isOwner && (app.store.get("feature:off:canvas") || app.store.get("feature:off:files"))) {
        gaps.add("canvas");
        break;
      }
      await attempt("canvas", async () => {
        const { file } = await call("files.info", { file: id });
        if (
          file?.id !== id ||
          file.is_public !== true ||
          !(file.channels?.includes(channel) || file.shares?.public?.[channel]) ||
          consent(app, file.user ?? "") === "denied" ||
          !(file.filetype === "quip" || ["canvas", "quip"].includes(file.mode))
        )
          throw Error();
        const read = await readSlackFile(app, file, 24000);
        if (read.kind !== "text") throw Error();
        extract(read.text, { basis: "channel canvas", link: host + "/docs/" + app.config.teamId + "/" + id });
      });
    }
  }
  if (turn.actionToken) {
    const users = await attempt("profile search", () => search(name + " " + role, "users"));
    for (const u of users ?? []) person(u.user_id ?? u.id);
  }
  const candidates = [...people].sort(
    ([, a], [, b]) => Number(!!b.listed) - Number(!!a.listed) || Number(!!b.self) - Number(!!a.self),
  );
  if (candidates.length > 32) gaps.add("additional profiles");
  const matches = [],
    contacts = [];
  for (let i = 0; i < Math.min(candidates.length, 32); i += 4) {
    const batch = candidates.slice(i, i + 4);
    const profiles = await Promise.all(batch.map(([id]) => attempt("profiles", () => member(app, id))));
    for (const [j, m] of profiles.entries()) {
      const [id, p] = batch[j]!;
      if (!m || m.id !== id || m.deleted || m.isBot || m.external || consent(app, id) === "denied") continue;
      const display = cut(m.name, 48);
      const profile = { basis: "profile title", link: host + "/team/" + id };
      const titled =
        roleLabel.test(m.title) && !negative.test(m.title) && !/\b(applicant|candidate|trainee)\b/i.test(m.title);
      const evidence = p.listed ?? (!p.disputed ? (p.self ?? (titled ? profile : undefined)) : undefined);
      if (evidence)
        matches.push({
          name: display,
          ...evidence,
          ...(titled && p.self ? { alsoInTitle: true } : {}),
          ...(p.disputed ? { conflictingEvidence: true } : {}),
        });
      else if (p.contact) contacts.push({ name: display, ...p.contact });
    }
  }
  signal.throwIfAborted();
  // Drop the lookup if any contributing channel changed visibility during the run.
  channels.clear();
  const verified = await Promise.all([...evidenceChannels].map(publicInfo));
  if (verified.some((c) => !c || (c.id === home?.id && c.name !== slug)))
    return { error: "channel visibility changed or couldn't be rechecked" };
  signal.throwIfAborted();
  if (matches.length > 24) gaps.add("additional matches");
  return {
    project: name,
    role,
    checked: [...checked],
    limitations: [...gaps],
    groups: groups.slice(0, 4).map(({ id, ...g }) => g),
    matches: matches.slice(0, 24),
    contactsOnly: contacts.slice(0, 4),
  };
}
export const projectRoster: Def = {
  name: "project_roster",
  group: "slack",
  input,
  description:
    "Research a Hack Club project's people using public Slack groups, profiles, posts, pins and canvases. Team contacts alone never establish another role.",
  progress: () => "checking project groups on slack",
  run: lookup,
};
