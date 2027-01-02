import type { App } from "../core/turn";
import { DAY, now } from "../store";
import { crossroads } from "./crossroads";

const urls = {
  phantom: "https://phantom.hackclub.com/api/shop",
  taiyaki: "https://taiyaki.hackclub.com/api/shop/items",
  tty: "https://tty.hackclub.com/api/shop/catalog",
  torque: "https://torque.hackclub.com/api/shop/marquee",
  forge: "https://forge.hackclub.com/shop",
  ongoing: "https://hackclub.com/api/v1/events?status=ongoing&limit=100",
  upcoming: "https://hackclub.com/api/v1/events?status=upcoming&limit=100",
  embassy: "https://hackclub.slack.com/archives/C0CMSF3G66N",
};
export type Feed = keyof typeof urls;
type Row = {
  name: string;
  description?: string;
  hours?: number;
  regional?: Record<string, number>;
  allowed?: string[];
  blocked?: string[];
  price?: string;
  note?: string;
  url?: string;
  endDate?: string;
  startDate?: string;
  channel?: string;
};
type Snapshot = { checked: number; rows: Row[]; stale?: boolean };
const feeds = Object.keys(urls) as Feed[];
const ttl = 30 * 60_000;
const positive = (x: unknown) => (typeof x === "number" && Number.isFinite(x) && x > 0 ? x : undefined);
const countries = (x: any) => (Array.isArray(x) ? x.filter((v) => typeof v === "string").map((v) => v.toUpperCase()) : []);
export function normalize(source: Feed, raw: any, rate?: number): Row[] {
  const list =
    source === "phantom"
      ? raw.products
      : source === "tty"
        ? raw.prizes
        : source === "forge"
          ? raw.props.shop_items
          : source === "ongoing" || source === "upcoming"
            ? raw.data
            : raw;
  if (!Array.isArray(list)) throw Error("invalid catalog");
  const rows: Row[] = [];
  for (const item of list) {
    if (typeof item?.name !== "string" || !item.name.trim()) continue;
    const row: Row = {
      name: item.name.slice(0, 150),
      description: typeof item.description === "string" ? item.description.slice(0, 160) : undefined,
    };
    switch (source) {
      case "ongoing":
      case "upcoming":
        Object.assign(row, { url: item.url, startDate: item.startDate, endDate: item.endDate, channel: item.slackChannel });
        break;
      case "phantom":
        if (!item.available || !positive(item.priceHours)) continue;
        row.hours = item.priceHours;
        row.regional = Object.fromEntries(
          Object.entries<any>(item.prices ?? {})
            .filter(([, p]) => positive(p?.priceHours))
            .map(([c, p]) => [c.toUpperCase(), p.priceHours]),
        );
        row.allowed = countries(item.countries?.allowed);
        row.blocked = countries(item.countries?.blocked);
        row.note =
          [item.requiresEligibility && "verification required", item.blackMarket && "locked", item.sale && "on sale"]
            .filter(Boolean)
            .join(", ") || undefined;
        break;
      case "taiyaki":
        if (!item.isActive || item.isDraft || !positive(item.cost)) continue;
        row.hours = item.cost;
        row.allowed = countries(item.regions);
        break;
      case "tty":
        if (!item.available || !positive(item.shells) || !positive(rate)) continue;
        row.hours = item.shells / rate!;
        row.price = `${item.shells} shells at ${rate}/h`;
        if (item.per) row.name += ` (${item.per})`;
        break;
      case "torque":
        if (!positive(item.price)) continue;
        row.price = item.price + " volts";
        row.note = "public sample";
        break;
      case "forge":
        if (!positive(item.coin_cost)) continue;
        row.price = item.coin_cost + " coins (rest of world)";
        break;
      case "embassy":
        row.hours = item.stamps / 10;
        row.price = item.stamps + " stamps";
        row.note = "unofficial India tracker, 11 stamps/h with zine";
        break;
    }
    rows.push(row);
  }
  if (!rows.length && !(source === "upcoming" && list.length === 0)) throw Error("empty catalog");
  return rows;
}

const channel = "C0CMSF3G66N";
async function publicTracker(app: App) {
  const { channel: c } = await app.slack.call("conversations.info", { channel });
  return c?.id === channel && c.is_private === false && c.is_member && !c.is_ext_shared && !c.is_org_shared;
}
function trackerRows(items: { bot_id?: string; text?: string }[]) {
  const inventory = new Map<string, number>();
  for (const m of items.slice().reverse()) {
    if (!m.bot_id) continue;
    const match =
      /\*(NEW ITEM ADDED!|ITEM UPDATE|Item Deleted!)\*\s+\*(.+?)\*\s+Price:\s+(?:~\d+~\s*-(?:>|&gt;)\s*)?\*(\d+)\*\s+stamps/.exec(
        m.text ?? "",
      );
    if (!match) continue;
    if (match[1] === "Item Deleted!") inventory.delete(match[2]!);
    else inventory.set(match[2]!, Number(match[3]));
  }
  return normalize(
    "embassy",
    Array.from(inventory, ([name, stamps]) => ({ name, stamps })),
  );
}

// A short-lived Slack event token can sometimes search the public tracker even
// when history is unavailable. Keep its partial result in this turn only.
async function trackerSearch(app: App, actionToken: string, query: string) {
  const publicNow = async () => {
    const { channel: c } = await app.slack.call("conversations.info", { channel });
    return (
      c?.id === channel &&
      c.is_private === false &&
      !c.is_ext_shared &&
      !c.is_org_shared &&
      c.name === "embassy-tracker-not-official"
    );
  };
  if (!(await publicNow())) return null;
  const words =
    query
      .match(/[a-z0-9]+/gi)
      ?.slice(0, 6)
      .join(" ") || "stamps";
  const result = await app.slack.call("assistant.search.context", {
    query: "in:embassy-tracker-not-official " + words,
    action_token: actionToken,
    channel_types: ["public_channel"],
    content_types: ["messages"],
    sort: "timestamp",
    sort_dir: "desc",
    limit: 20,
  });
  const items: { bot_id: string; text: string }[] = [];
  const authors = new Map<string, boolean>();
  for (const m of result.results?.messages ?? []) {
    if (m.channel_id !== channel || !m.author_user_id || !m.content?.includes("stamps")) continue;
    const id = m.author_user_id;
    if (!authors.has(id) && authors.size < 3) {
      const { user } = await app.slack.call("users.info", { user: id });
      authors.set(id, user?.is_bot === true && !user.is_stranger);
    }
    if (authors.get(id)) items.push({ bot_id: id, text: m.content });
  }
  if (!items.length || !(await publicNow())) return null;
  return { rows: trackerRows(items), checked: now(), stale: false };
}

async function readFeed(app: App, source: Feed): Promise<Row[]> {
  if (source === "embassy") {
    if (!(await publicTracker(app))) throw Error("tracker unavailable");
    const { items } = await app.slack.paginate("conversations.history", { channel, limit: 200 }, "messages", 5);
    if (!(await publicTracker(app))) throw Error("tracker unavailable");
    return trackerRows(items);
  }
  const signal = AbortSignal.timeout(7500);
  const read = async (url: string) => {
    const res = await app.fetch(url, { signal, redirect: "error", headers: { "user-agent": "Breezy-Slack-bot" } });
    if (!res.ok || !res.body) throw Error("feed unavailable");
    const chunks: Uint8Array[] = [];
    let size = 0;
    for await (const chunk of res.body) {
      size += chunk.length;
      if (size > 1_200_000) throw Error("feed too large");
      chunks.push(chunk);
    }
    return Buffer.concat(chunks).toString("utf8");
  };
  const text = await read(urls[source]);
  const json = source === "forge" ? /<script data-page="app"[^>]*>(.*?)<\/script>/s.exec(text)?.[1] : text;
  const rate = source === "tty" ? JSON.parse(await read("https://tty.hackclub.com/api/shop/rate")).rate : undefined;
  return normalize(source, JSON.parse(json ?? ""), rate);
}

// Only one request per source, including when a turn coincides with a refresh.
const pending = new WeakMap<App, Map<Feed, Promise<Snapshot | null>>>();
export function snapshot(app: App, source: Feed): Promise<Snapshot | null> {
  let active = pending.get(app);
  if (!active) {
    active = new Map();
    pending.set(app, active);
  }
  const existing = active.get(source);
  if (existing) return existing;
  const key = "shop:" + source;
  const prior = app.store.get<Snapshot>(key);
  if (prior && now() - prior.checked < ttl) return Promise.resolve(prior);
  if (app.store.get(key + ":retry")) return Promise.resolve(prior ? { ...prior, stale: true } : null);
  const task = readFeed(app, source)
    .then((rows) => {
      if (
        prior &&
        prior.rows.length >= 6 &&
        rows.length < prior.rows.length / 2 &&
        (app.store.get<number>(key + ":drops") ?? 0) < 2
      ) {
        app.store.put(key + ":drops", (app.store.get<number>(key + ":drops") ?? 0) + 1, DAY);
        throw Error("suspect partial feed");
      }
      const fresh = { rows, checked: now() };
      app.store.del(key + ":drops");
      app.store.put(key, fresh, 7 * DAY);
      return fresh;
    })
    .catch(() => {
      app.store.put(key + ":retry", true, 5 * 60_000);
      return prior ? { ...prior, stale: true } : null;
    })
    .finally(() => active!.delete(source));
  active.set(source, task);
  return task;
}

export async function syncShops(app: App) {
  // Sequential so the service never parses several large feeds at once.
  for (const source of feeds) await snapshot(app, source);
  await crossroads(app, AbortSignal.timeout(8000));
}

export async function searchShops(
  app: App,
  source: string,
  query = "",
  country = "",
  offset = 0,
  best = false,
  actionToken?: string,
) {
  const selected = feeds.filter((f) =>
    source === "programs"
      ? ["ongoing", "upcoming"].includes(f)
      : source === "all"
        ? !["ongoing", "upcoming"].includes(f)
        : f === source,
  );
  const region = country.toUpperCase();
  const terms = query
    .toLowerCase()
    .split(",")
    .map((s) => s.trim().split(/\s+/));
  const matches = (text: string) => terms.some((words) => words.every((w) => text.toLowerCase().includes(w)));
  const entries: { name: string; shop: string; hours?: number; valuePerHour?: number; excluded?: boolean }[] = [];
  const coverage: Record<string, unknown> = {};
  for (const shop of selected) {
    let data = await snapshot(app, shop);
    let partial = false;
    if (!data || (shop === "embassy" && !(await publicTracker(app).catch(() => false)))) {
      data =
        shop === "embassy" && source === "embassy" && actionToken && !app.store.get("feature:off:slack")
          ? await trackerSearch(app, actionToken, query).catch(() => null)
          : null;
      if (!data) {
        coverage[shop] = "unavailable";
        continue;
      }
      partial = true;
    }
    coverage[shop] = {
      url: urls[shop],
      ...(partial ? { coverage: "recent public search matches only, price or availability may have changed" } : {}),
      asOf: new Date(data.checked).toISOString(),
      stale: !!data.stale,
    };
    for (const { regional, allowed, blocked, ...row } of data.rows) {
      if (!matches(row.name + " " + (row.description ?? ""))) continue;
      const hours = regional?.[region] ?? (region ? regional?.WORLDWIDE : undefined) ?? row.hours;
      const excluded = region ? !!(blocked?.includes(region) || (allowed?.length && !allowed.includes(region))) : undefined;
      const amount = Number(/\$([\d.]+)/.exec(row.name)?.[1]);
      entries.push({
        ...row,
        shop,
        hours,
        excluded,
        ...(!region
          ? { allowed: allowed?.length ? allowed : undefined, blocked: blocked?.length ? blocked : undefined }
          : {}),
        valuePerHour: hours && amount ? +(amount / hours).toFixed(2) : undefined,
      });
    }
  }
  if (source === "all" || source === "crossroads") {
    const sheet = await crossroads(app, AbortSignal.timeout(7500), "", region, 0, 500);
    coverage.crossroads = { source: sheet.source, asOf: sheet.checked, warning: sheet.warning, region: sheet.region };
    for (const row of sheet.items ?? [])
      if (matches(row.name)) entries.push({ ...row, excluded: row.excludedHere, shop: "crossroads" });
  }
  const rows = best
    ? entries.filter((r) => r.valuePerHour && !r.excluded).sort((a, b) => b.valuePerHour! - a.valuePerHour!)
    : entries;
  return {
    coverage,
    total: rows.length,
    items: rows.slice(offset, offset + 10),
    next: offset + 10 < rows.length ? offset + 10 : null,
  };
}
