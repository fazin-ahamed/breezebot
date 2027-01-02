// Breezy's own state. Mastra memory lives in a separate libSQL file.
import { Database } from "bun:sqlite";

export const DAY = 86_400_000;
export const now = () => Date.now();
export const id = () => crypto.randomUUID().replaceAll("-", "").slice(0, 12);

const SCHEMA = `
PRAGMA journal_mode = WAL;
PRAGMA synchronous = NORMAL;
PRAGMA busy_timeout = 3000;
PRAGMA cache_size = -512;
CREATE TABLE IF NOT EXISTS kv(key TEXT PRIMARY KEY, value TEXT NOT NULL, expires INTEGER);
CREATE TABLE IF NOT EXISTS events(id TEXT PRIMARY KEY, at INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS consent(user TEXT PRIMARY KEY, status TEXT NOT NULL, at INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS ledger(month TEXT, scope TEXT, amount INTEGER NOT NULL, PRIMARY KEY(month, scope));
CREATE TABLE IF NOT EXISTS usage(at INTEGER, model TEXT, feature TEXT, user TEXT, input INTEGER, cached INTEGER, output INTEGER, cost INTEGER, ms INTEGER, ok INTEGER);
CREATE INDEX IF NOT EXISTS usage_at ON usage(at);
CREATE TABLE IF NOT EXISTS facts(
  id TEXT PRIMARY KEY, user TEXT NOT NULL, scope TEXT NOT NULL, channel TEXT NOT NULL, thread TEXT NOT NULL,
  private INTEGER NOT NULL, kind TEXT NOT NULL, subject TEXT NOT NULL, body TEXT NOT NULL,
  ts TEXT, created INTEGER NOT NULL, updated INTEGER NOT NULL, expires INTEGER,
  status TEXT NOT NULL DEFAULT 'active', superseded_by TEXT, evidence TEXT NOT NULL DEFAULT '[]', vector BLOB);
CREATE INDEX IF NOT EXISTS facts_owner ON facts(user, status);
CREATE VIRTUAL TABLE IF NOT EXISTS facts_fts USING fts5(id UNINDEXED, body, subject, tokenize='porter unicode61');
CREATE TABLE IF NOT EXISTS threads(
  key TEXT PRIMARY KEY, active_user TEXT, last_bot INTEGER, last_reply TEXT, muted TEXT NOT NULL DEFAULT '[]', left_at INTEGER, mention_only INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS confirmations(
  id TEXT PRIMARY KEY, kind TEXT NOT NULL, user TEXT NOT NULL, channel TEXT NOT NULL, thread TEXT NOT NULL,
  payload TEXT NOT NULL, expires INTEGER NOT NULL, used INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS schedules(
  id TEXT PRIMARY KEY, kind TEXT NOT NULL, user TEXT NOT NULL, channel TEXT NOT NULL, thread TEXT NOT NULL,
  prompt TEXT NOT NULL, spec TEXT NOT NULL, next INTEGER NOT NULL, status TEXT NOT NULL DEFAULT 'active', failures INTEGER NOT NULL DEFAULT 0, created INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS schedules_due ON schedules(status, next);
CREATE TABLE IF NOT EXISTS jobs(
  id TEXT PRIMARY KEY, user TEXT NOT NULL, channel TEXT NOT NULL, thread TEXT NOT NULL, goal TEXT NOT NULL,
  steps TEXT NOT NULL DEFAULT '[]', status TEXT NOT NULL, result TEXT, created INTEGER NOT NULL, updated INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS audit(at INTEGER, user TEXT, action TEXT, detail TEXT);
-- One row per answered message, for the dashboard. No message text.
CREATE TABLE IF NOT EXISTS turns(id TEXT PRIMARY KEY, at INTEGER NOT NULL, user TEXT, channel TEXT, kind TEXT, model TEXT, steps INTEGER, tools TEXT, ms INTEGER, cost INTEGER, status TEXT);
CREATE TABLE IF NOT EXISTS turn_usage(turn TEXT PRIMARY KEY, at INTEGER, input INTEGER, cached INTEGER, output INTEGER, savings INTEGER, cost INTEGER, calls INTEGER, web INTEGER);
CREATE INDEX IF NOT EXISTS turns_at ON turns(at);
CREATE TABLE IF NOT EXISTS ratings(turn TEXT, user TEXT, vote TEXT, at INTEGER, PRIMARY KEY(turn, user));
CREATE TABLE IF NOT EXISTS skills(name TEXT PRIMARY KEY, about TEXT NOT NULL, body TEXT NOT NULL, by_user TEXT, updated INTEGER NOT NULL, uses INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS runs(schedule TEXT, at INTEGER, ok INTEGER, note TEXT);
CREATE TABLE IF NOT EXISTS servers(id TEXT PRIMARY KEY, user TEXT NOT NULL, name TEXT NOT NULL, url TEXT NOT NULL, token TEXT, tools TEXT NOT NULL DEFAULT '[]', error TEXT, created INTEGER NOT NULL, UNIQUE(user, name));
CREATE TABLE IF NOT EXISTS samples(at INTEGER, rss INTEGER);
`;

export class Store {
  readonly db: Database;
  constructor(path: string) {
    this.db = new Database(path, { create: true });
    this.db.exec(SCHEMA);
  }
  run(sql: string, ...args: any[]) { return this.db.query(sql).run(...args); }
  all<T = any>(sql: string, ...args: any[]): T[] { return this.db.query(sql).all(...args) as T[]; }
  one<T = any>(sql: string, ...args: any[]): T | null { return (this.db.query(sql).get(...args) as T) ?? null; }
  tx<T>(fn: () => T): T { return this.db.transaction(fn).immediate(); }

  get<T = any>(key: string): T | null {
    const row = this.one<{ value: string; expires: number | null }>("SELECT value, expires FROM kv WHERE key = ?", key);
    if (!row) return null;
    if (row.expires && row.expires < now()) { this.del(key); return null; }
    return JSON.parse(row.value) as T;
  }
  put(key: string, value: unknown, ttlMs?: number) {
    this.run("INSERT INTO kv(key, value, expires) VALUES(?, ?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value, expires = excluded.expires",
      key, JSON.stringify(value), ttlMs ? now() + ttlMs : null);
  }
  del(key: string) { this.run("DELETE FROM kv WHERE key = ?", key); }
  // False when Slack redelivers an event we already took.
  claimEvent(eventId: string): boolean {
    return this.run("INSERT OR IGNORE INTO events(id, at) VALUES(?, ?)", eventId, now()).changes > 0;
  }
  audit(user: string, action: string, detail = "") {
    this.run("INSERT INTO audit(at, user, action, detail) VALUES(?, ?, ?, ?)", now(), user, action, detail.slice(0, 200));
  }
  prune() {
    const t = now();
    this.run("DELETE FROM events WHERE at < ?", t - DAY);
    this.run("DELETE FROM kv WHERE expires IS NOT NULL AND expires < ?", t);
    this.run("DELETE FROM confirmations WHERE expires < ?", t);
    this.run("DELETE FROM audit WHERE at < ?", t - 90 * DAY);
    this.run("DELETE FROM usage WHERE at < ?", t - 92 * DAY);
    for (const f of this.all<{ id: string }>("SELECT id FROM facts WHERE expires IS NOT NULL AND expires < ?", t)) this.dropFact(f.id);
    this.run("DELETE FROM schedules WHERE status = 'done' AND created < ?", t - 30 * DAY);
    this.run("DELETE FROM jobs WHERE updated < ?", t - 7 * DAY);
    this.run("DELETE FROM turn_usage WHERE at < ?", t - 30 * DAY);
    this.run("DELETE FROM turns WHERE at < ?", t - 30 * DAY);
    this.run("DELETE FROM ratings WHERE at < ?", t - 90 * DAY);
    this.run("DELETE FROM runs WHERE at < ?", t - 30 * DAY);
    this.run("DELETE FROM samples WHERE at < ?", t - 7 * DAY);
    this.db.exec("PRAGMA optimize; PRAGMA wal_checkpoint(PASSIVE)");
  }
  dropFact(factId: string) {
    // Remove derived summaries no matter which deletion path was used.
    for(const o of this.all("SELECT id FROM facts WHERE kind='observation' AND evidence LIKE ?",'%"'+factId+'"%')){
      this.run("DELETE FROM facts WHERE id=?",o.id);
      this.run("DELETE FROM facts_fts WHERE id=?",o.id);
    }
    this.run("DELETE FROM facts WHERE id = ?", factId);
    this.run("DELETE FROM facts_fts WHERE id = ?", factId);
  }
  close() { this.db.close(); }
}
