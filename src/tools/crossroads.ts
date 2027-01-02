// Crossroads' public planning sheet is dated evidence. Shop checkout can differ.
import type { App } from "../core/turn";
import { now } from "../store";

type Row = { name: string; hours: number; tickets?: number; rates: Record<string, number>; excluded: string[] };
type Sheet = { url: string; checked: number; items: Row[] };
const cacheKey = "ysws:crossroads:sheet";
const planning = "https://api.github.com/repos/hackclub/crossroads/contents/planning";

export function parseSheet(text: string): Row[] {
  const [header, ...lines] = text.trim().split(/\r?\n/);
  const columns = header!.split(",").map((v) => v.trim().replace(/^"|"$/g, ""));
  if (!["item", "hours_after", "excluded_countries"].every((c) => columns.includes(c))) throw Error("sheet layout changed");
  const result: Row[] = [];
  for (const line of lines) {
    if (!line.trim()) continue;
    const cells = line
      .split(/,(?=(?:[^"]*"[^"]*")*[^"]*$)/)
      .map((v) => v.trim().replace(/^"|"$/g, "").replaceAll('""', '"'));
    const cell = (name: string) => cells[columns.indexOf(name)] ?? "";
    const hours = Number(cell("hours_after"));
    const name = cell("item");
    if (!name || !Number.isFinite(hours) || hours <= 0 || cells.length !== columns.length) continue;
    const rates: Record<string, number> = {};
    for (const col of columns) {
      const region = /^(?:EU \()?([A-Z]{2})\)? \$\/hour$/.exec(col)?.[1];
      const value = Number(cell(col).replace(/^\$/, ""));
      if (region && Number.isFinite(value) && value > 0) rates[region] = value;
    }
    const tickets = Number(cell("tickets_after"));
    result.push({
      name,
      hours,
      rates,
      tickets: Number.isFinite(tickets) && tickets > 0 ? tickets : undefined,
      excluded: cell("excluded_countries")
        .toUpperCase()
        .split(/[\s,;]+/)
        .filter(Boolean),
    });
  }
  if (!result.length) throw Error("empty price sheet");
  return result;
}

const pendingSheets=new WeakMap<App,Promise<Sheet>>();
function refreshSheet(app:App){
 let task=pendingSheets.get(app);
 if(!task){task=latest(app,AbortSignal.timeout(4500)).finally(()=>pendingSheets.delete(app));pendingSheets.set(app,task)}
 return task;
}
async function latest(app: App, signal: AbortSignal): Promise<Sheet> {
  const read = async (url: string) => {
    const response = await app.fetch(url, { signal, redirect: "error", headers: { "user-agent": "Breezy-Slack-bot" } });
    if (!response.ok || !response.body) throw Error("price sheet unavailable");
    const parts: Uint8Array[] = [];
    let size = 0;
    for await (const part of response.body) {
      size += part.length;
      if (size > 512_000) throw Error("unexpected file size");
      parts.push(part);
    }
    return Buffer.concat(parts).toString("utf8");
  };
  const names = (JSON.parse(await read(planning)) as { name: string }[])
    .map((e) => e.name)
    .filter((n) => /^shop-price-per-hour-\d{4}-\d{2}-\d{2}\.csv$/.test(n))
    .sort();
  const file = names.at(-1);
  if (!file) throw Error("missing price sheet");
  const url = "https://raw.githubusercontent.com/hackclub/crossroads/HEAD/planning/" + file;
  return { url, items: parseSheet(await read(url)), checked: now() };
}

export async function crossroads(app: App, signal: AbortSignal, find = "", country = "", offset = 0, limit = 10) {
  let sheet = app.store.get<Sheet>(cacheKey);
  let warning: string | undefined;
  if (!sheet || now() - sheet.checked > 30 * 60_000) {
    try {
      const fresh = await refreshSheet(app);
      signal.throwIfAborted();
      if (sheet && sheet.items.length >= 6 && fresh.items.length < sheet.items.length / 2)
        throw Error("partial price sheet");
      sheet = fresh;
      app.store.put(cacheKey, sheet, 7 * 86400_000);
    } catch {
      signal.throwIfAborted();
      if (!sheet) return { warning: "Public sheet unavailable. Use the dated notes and verify in Slack." };
      warning = "Refresh failed. Last known sheet only.";
    }
  }
  const terms = find.toLowerCase().split(/\s+/).filter(Boolean);
  const matches = sheet.items.filter((row) => terms.every((t) => row.name.toLowerCase().includes(t)));
  const region = country.toUpperCase() || "US";
  const items = matches.slice(offset, offset + limit).map(({ rates, ...row }) => ({
    ...row,
    valuePerHour: rates[region],
    ...(country ? { excludedHere: row.excluded.includes(region) } : {}),
  }));
  return {
    source: sheet.url,
    region,
    checked: new Date(sheet.checked).toISOString(),
    warning,
    total: matches.length,
    next: offset + items.length < matches.length ? offset + items.length : null,
    items,
  };
}
