// A small Slack Web API client. Only what Breezy calls, no SDK in memory.
export class SlackError extends Error {
  constructor(public method: string, public code: string) { super(`slack ${method}: ${code}`); }
}

const JSON_METHODS = new Set([
  "chat.postMessage", "chat.update", "chat.postEphemeral", "chat.startStream", "chat.appendStream", "chat.stopStream",
  "views.publish", "views.open", "assistant.threads.setStatus", "assistant.search.context", "canvases.create", "canvases.edit",
  "conversations.canvases.create", "canvases.sections.lookup", "reactions.add", "reactions.remove",
]);

export type Call = <T = any>(method: string, params?: Record<string, unknown>, opts?: { token?: string; signal?: AbortSignal }) => Promise<T>;

export class Slack {
  constructor(private token: string, private base: typeof fetch = fetch) {}

  call: Call = async (method, params = {}, opts = {}) => {
    const json = JSON_METHODS.has(method);
    const body = json
      ? JSON.stringify(params)
      : new URLSearchParams(Object.entries(params)
          .filter(([, v]) => v !== undefined && v !== null)
          .map(([k, v]) => [k, typeof v === "object" ? JSON.stringify(v) : String(v)])).toString();
    for (let attempt = 0; ; attempt++) {
      const signal = opts.signal ? AbortSignal.any([opts.signal, AbortSignal.timeout(15_000)]) : AbortSignal.timeout(15_000);
      const res = await this.base(`https://slack.com/api/${method}`, {
        method: "POST",
        headers: {
          authorization: `Bearer ${opts.token ?? this.token}`,
          "content-type": json ? "application/json; charset=utf-8" : "application/x-www-form-urlencoded",
        },
        body,
        signal,
      });
      if (res.status === 429 && attempt < 2) {
        const wait = Math.min(10, Number(res.headers.get("retry-after")) || 1);
        await new Promise((r) => setTimeout(r, wait * 1000));
        continue;
      }
      const data: any = await res.json().catch(() => ({ ok: false, error: `http_${res.status}` }));
      if (!data.ok) throw new SlackError(method, String(data.error ?? "unknown"));
      return data;
    }
  };

  // Follow cursors until the end or `pages` pages.
  async paginate<T = any>(method: string, params: Record<string, unknown>, key: string, pages = 3, opts: { token?: string } = {}): Promise<{ items: T[]; complete: boolean }> {
    const items: T[] = [];
    let cursor: string | undefined;
    for (let i = 0; i < pages; i++) {
      const data: any = await this.call(method, { ...params, cursor }, opts);
      items.push(...(data[key] ?? []));
      cursor = data.response_metadata?.next_cursor || undefined;
      if (!cursor) return { items, complete: true };
    }
    return { items, complete: false };
  }

  // Slack-hosted file download, size-capped.
  async download(url: string, maxBytes: number): Promise<Uint8Array> {
    const parsed = new URL(url);
    if (parsed.protocol !== "https:" || !/(^|\.)slack\.com$/.test(parsed.hostname)) throw new Error("not a Slack file URL");
    const res = await this.base(url, { headers: { authorization: `Bearer ${this.token}` }, redirect: "error", signal: AbortSignal.timeout(20_000) });
    if (!res.ok || !res.body) throw new Error(`file download failed (${res.status})`);
    const chunks: Uint8Array[] = [];
    let size = 0;
    for await (const chunk of res.body as any as AsyncIterable<Uint8Array>) {
      size += chunk.length;
      if (size > maxBytes) throw new Error("file is too large");
      chunks.push(chunk);
    }
    return Buffer.concat(chunks);
  }
}
