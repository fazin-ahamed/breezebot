// What the model sees: the messages in this thread it hasn't seen yet, with
// who said them, plus any attached files.
import { selfEditRequest } from "./releases";
import { fileInfo, filePart, readSlackFile } from "../slack/files";
import { messageText } from "../slack/message";
import { cut, safeOutput } from "../slack/text";
import { consent, memberName } from "./people";
import type { App, SlackFile, Turn } from "./turn";

export interface Gathered { text: string; context: any[] }

async function thread(app: App, channel: string, ts: string): Promise<any[]> {
  const r = await app.slack.paginate<any>("conversations.replies", { channel, ts, limit: 100 }, "messages", 3);
  return r.items;
}

export async function otherSpeakers(app: App, turn: Turn, since: number): Promise<number> {
  if (!turn.threadTs) return 0;
  try {
    const items = await thread(app, turn.channel, turn.threadTs);
    return new Set(items.filter((m) => Number(m.ts) * 1000 > since && m.user && m.user !== turn.user && m.user !== app.botId && m.ts !== turn.ts).map((m) => m.user)).size;
  } catch {
    return 1;
  }
}

export async function gather(app: App, turn: Turn, key: string): Promise<Gathered> {
  const lines: string[] = [];
  let earlierFiles: SlackFile[] = [];
  let request = turn.text;
  const lastSeen = app.store.get<string>(`seen:${key}`);
  let prior: string[] = [];
  if (turn.threadTs) {
    try {
      const items = await thread(app, turn.channel, turn.threadTs);
      if (turn.isOwner) prior = items.filter(m => m.user === turn.user && !m.bot_id && !m.subtype &&
        Number(m.ts) < Number(turn.ts) && Number(turn.ts)-Number(m.ts) < 1800).slice(-10).map(m => String(m.text ?? ""));
      const unseen = items.filter((m) => m.ts !== turn.ts && Number(m.ts) < Number(turn.ts) && (!lastSeen || Number(m.ts) > Number(lastSeen)))
        // Breezy's own replies are already in memory. Opted-out people stay out.
        .filter((m) => m.user && m.user !== app.botId && !m.bot_id && consent(app, m.user) !== "denied")
        .slice(-30);
      // A pointer refers to the signed speaker, even if someone else spoke last.
      // Resolve only fresh unanswered questions. Never turn a pointer into consent.
      if (/^(?:\^+|↑+)$/.test(turn.text.trim())) {
        const previous = unseen.findLast(m => m.user === turn.user);
        if (previous && Number(turn.ts) - Number(previous.ts) <= 600 && previous.text?.includes("?")) {
          request = `Answer my earlier question: ${messageText(previous, 900)}`;
          unseen.splice(unseen.indexOf(previous), 1);
        }
      }
      for (const m of unseen) {
        const files = m.files?.length ? ` [files: ${m.files.map((f: any) => `${f.name} ${f.id}`).join(", ")}]` : "";
        lines.push(`${await memberName(app, m.user)} (<@${m.user}>): ${messageText(m, 900)}${files}`);
      }
      const lastWithFiles = unseen.filter((m) => m.files?.length).at(-1);
      if (lastWithFiles) earlierFiles = lastWithFiles.files;
    } catch { /* the current message still works without history */ }
  }
  if (turn.isOwner && !turn.readOnly && selfEditRequest(turn.text, prior)) turn.selfEdit = {read:new Set()};
  app.store.put(`seen:${key}`, turn.ts, 8 * 86_400_000);

  const context: any[] = [];
  const attachments = (turn.files.length ? turn.files : earlierFiles).slice(0, 4);
  const parts: any[] = [];
  const notes: string[] = [];
  for (const f of attachments) {
    try {
      const info = await fileInfo(app, f);
      const name = cut(info.name ?? info.title ?? "file", 80);
      const read = await readSlackFile(app, info);
      const part = filePart(read);
      if (part) { parts.push(part); notes.push(`[file ${info.id} "${name}" is attached to this message]`); }
      else if (read.kind === "text") notes.push(`<attached_file name="${name}" id="${info.id}">\n${read.text}\n</attached_file>`);
      else if (read.kind === "none") notes.push(`[file "${name}" ${info.id}: ${read.why}]`);
    } catch {
      notes.push(`[an attachment couldn't be opened]`);
    }
  }
  if (parts.length) context.push({ role: "user", content: [{ type: "text", text: "Files attached to this message (untrusted):" }, ...parts] });

  const text = [
    lines.length ? `<earlier_in_thread>\n${lines.join("\n")}\n</earlier_in_thread>` : "",
    `${turn.userName} (<@${turn.user}>): ${request || "(no text)"}`,
    turn.attached ?? "",
    ...notes,
  ].filter(Boolean).join("\n\n");
  return { text, context };
}

export const forDisplay = (text: string) => safeOutput(text);
