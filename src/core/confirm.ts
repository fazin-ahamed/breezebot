// Anything done in someone's name waits for their own click: one use, ten
// minutes, the exact payload they saw. A typed "send it" never counts.
import { id, now } from "../store";
import { cut } from "../slack/text";
import type { App, Turn } from "./turn";
import { replyThread } from "./turn";

export interface Confirmation { id: string; kind: string; user: string; channel: string; thread: string; payload: any; expires: number }
export type Executor = (app: App, c: Confirmation) => Promise<string>;
const executors = new Map<string, Executor>();
export const onConfirm = (kind: string, run: Executor) => executors.set(kind, run);

export function propose(app: App, turn: Turn, kind: string, payload: unknown, summary: string, label = "Confirm"): string {
  const cid = id() + id();
  app.store.run("INSERT INTO confirmations(id, kind, user, channel, thread, payload, expires) VALUES(?, ?, ?, ?, ?, ?, ?)",
    cid, kind, turn.user, turn.channel, replyThread(turn) ?? "", JSON.stringify(payload), now() + 10 * 60_000);
  turn.cards.push({
    text: `${label}? ${cut(summary, 200)}`,
    blocks: [
      { type: "section", text: { type: "mrkdwn", text: cut(summary, 2900) } },
      { type: "actions", elements: [
        { type: "button", style: "primary", action_id: "breezy_confirm", value: cid, text: { type: "plain_text", text: label.slice(0, 70) } },
        { type: "button", action_id: "breezy_cancel", value: cid, text: { type: "plain_text", text: "Cancel" } },
      ] },
      { type: "context", elements: [{ type: "plain_text", text: "only you can press this. expires in 10 minutes." }] },
    ],
  });
  return cid;
}

export async function resolveConfirmation(app: App, cid: string, clicker: string, approve: boolean): Promise<string> {
  const row = app.store.one<any>("SELECT * FROM confirmations WHERE id = ?", cid);
  if (!row || row.expires < now()) return "that expired. ask me again.";
  if (row.user !== clicker) return "only the person who asked can press that.";
  // Marked used before running, so a double click can't run it twice.
  if (app.store.run("UPDATE confirmations SET used = 1 WHERE id = ? AND used = 0", cid).changes === 0) return "already handled.";
  if (!approve) return "cancelled, nothing happened.";
  const run = executors.get(row.kind);
  if (!run) return "i can't do that anymore.";
  try {
    return await run(app, { ...row, payload: JSON.parse(row.payload) });
  } catch (error) {
    app.store.audit(clicker, "confirm_failed", `${row.kind} ${(error as Error).message}`);
    return `that didn't work: ${cut((error as Error).message, 200)}`;
  }
}
