import { messageLink } from "../slack/text";
import { type App, type Turn } from "../core/turn";
import { shownHere, visibleSql, type Fact } from "./facts";

// Build one hop on demand from visible records. There is no second copy of a
// deleted memory and no edge across visibility boundaries.
export function projectContext(app: App, turn: Turn, query: string) {
  const v = visibleSql(turn);
  const rows = app.store
    .all<Fact>(`SELECT * FROM facts WHERE ${v.where} AND kind!='preference' ORDER BY updated DESC LIMIT 180`, ...v.args)
    .filter((f) => shownHere(turn, f));
  const keys = (f: Fact) =>
    [f.subject, ...(f.body.match(/github\.com\/[\w.-]+\/[\w.-]+|<[#@][A-Z0-9]+>/gi) ?? [])]
      .filter(Boolean)
      .map((k) => k.toLowerCase());
  const q = query.toLowerCase().trim();
  const direct = rows.filter((f) => (f.subject + " " + f.body).toLowerCase().includes(q)).slice(0, 10);
  const links = new Set(direct.flatMap(keys));
  const related = rows.filter((f) => !direct.includes(f) && keys(f).some((k) => links.has(k))).slice(0, 5);
  return [...direct, ...related].map((f) => ({
    id: f.id,
    kind: f.kind,
    project: f.subject,
    body: f.body,
    by: f.user,
    links: keys(f),
    date: new Date(f.updated).toISOString().slice(0, 10),
    evidence: JSON.parse(f.evidence),
    ...(f.ts && f.channel === turn.channel ? { source: messageLink(app.domain, f.channel, f.ts, f.thread) } : {}),
  }));
}
