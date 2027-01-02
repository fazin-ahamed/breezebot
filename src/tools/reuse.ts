import type { App } from "../core/turn";
import { looksSecret } from "../memory/facts";

// Cache anonymous public sources only. No Slack data, private repo, account,
// signed URL, or conversation text is ever used as shared evidence.
const pending = new WeakMap<App, Map<string, Promise<unknown>>>();
export const freshRequest = (q: string) =>
  /\b(now|today|current|latest|newest|live|refresh|again|recheck|verify|updated|just changed)\b/i.test(q);
export async function reuse<T>(
  app: App,
  namespace: string,
  query: string,
  fresh: boolean,
  load: () => Promise<T>,
  usable: (value: T) => boolean,
) {
  const key = "public:" + namespace + ":" + new Bun.CryptoHasher("sha256").update(query).digest("hex");
  let tasks = pending.get(app);
  if (!tasks) {
    tasks = new Map();
    pending.set(app, tasks);
  }
  const running = tasks.get(key);
  if (running) return running as Promise<T>;
  const cached = app.store.get<T>(key);
  if (!fresh && cached != null) return cached;
  const task = load()
    .then((value) => {
      if (usable(value)) {
        const s = JSON.stringify(value);
        if (s.length <= 12000 && !looksSecret(s)) {
          app.store.put(key, value, 5 * 60000);
          app.store.run(
            "DELETE FROM kv WHERE key LIKE 'public:%' AND key NOT IN (SELECT key FROM kv WHERE key LIKE 'public:%' ORDER BY expires DESC LIMIT 128)",
          );
        }
      }
      return value;
    })
    .finally(() => tasks.delete(key));
  tasks.set(key, task);
  return task;
}
export function publicPage(url: string) {
  try {
    const u = new URL(url);
    return (
      u.protocol === "https:" &&
      !u.username &&
      !u.password &&
      !u.search &&
      !u.hash &&
      /^(?:docs\.rs|developer\.mozilla\.org|docs\.github\.com|hackclub\.com|ysws\.hackclub\.com|en\.wikipedia\.org|developers\.openai\.com)$/.test(
        u.hostname,
      )
    );
  } catch {
    return false;
  }
}
