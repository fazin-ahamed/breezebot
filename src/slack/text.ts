// Formatting and parsing for Slack text.
export const cut = (s: string, n: number) => (s.length <= n ? s : `${s.slice(0, Math.max(0, n - 1))}…`);

// Model output must never ping a channel or a person on its own.
export function safeOutput(text: string): string {
  return outsideCode(text, (part) => part
    .replace(/<!(channel|here|everyone|subteam\^[^>]*)[^>]*>/g, "@\u200b$1")
    .replace(/<@([UW][A-Z0-9]+)(\|[^>]*)?>/g, "`@$1`")
    .replace(/(^|[^\w`])@(channel|here|everyone)\b/g, "$1@\u200b$2")
    // No em or en dashes, as Fazin asked.
    .replace(/(\d) ?[\u2013] ?(\d)/g, "$1-$2")
    .replace(/ ?[\u2014\u2013] ?/g, ", "));
}

// Leave fenced and inline code as the model wrote it.
function outsideCode(text: string, fix: (s: string) => string): string {
  return text.split(/(```[\s\S]*?```|`[^`\n]*`)/).map((part, i) => (i % 2 ? part : fix(part))).join("");
}

export const mentionsIn = (text: string) => [...text.matchAll(/<@([UW][A-Z0-9]+)(?:\|[^>]*)?>/g)].map((m) => m[1]!);
export const channelsIn = (text: string) => [...text.matchAll(/<#([CG][A-Z0-9]+)(?:\|[^>]*)?>/g)].map((m) => m[1]!);
export const linksIn = (text: string) => [...text.matchAll(/<(https?:\/\/[^|>\s]+)(?:\|[^>]*)?>|(?<![<|])(https?:\/\/[^\s<>|]+)/g)].map((m) => m[1] ?? m[2]!);

export const stripMention = (text: string, botId: string) =>
  text.replace(new RegExp(`<@${botId}(\\|[^>]*)?>`, "g"), "").replace(/[ \t]+/g, " ").trim();

export function messageLink(domain: string, channel: string, ts: string, thread?: string): string {
  const base = `https://${domain}.slack.com/archives/${channel}/p${ts.replace(".", "")}`;
  return thread && thread !== ts ? `${base}?thread_ts=${thread}&cid=${channel}` : base;
}

export function parseMessageLink(url: string): { channel: string; ts: string; thread?: string } | null {
  const m = url.match(/slack\.com\/archives\/([CGD][A-Z0-9]+)\/p(\d{10})(\d{6})(?:\?[^ >]*thread_ts=([\d.]+))?/);
  return m ? { channel: m[1]!, ts: `${m[2]}.${m[3]}`, thread: m[4] } : null;
}

// Slack markdown blocks take 12k characters. Split on paragraph boundaries.
export function markdownBlocks(text: string): object[] {
  const blocks: object[] = [];
  let rest = text.trim() || "(empty)";
  while (rest.length && blocks.length < 10) {
    let end = rest.length <= 11_000 ? rest.length : rest.lastIndexOf("\n\n", 11_000);
    if (end < 2_000) end = Math.min(rest.length, 11_000);
    blocks.push({ type: "markdown", text: rest.slice(0, end) });
    rest = rest.slice(end).trim();
  }
  return blocks;
}
