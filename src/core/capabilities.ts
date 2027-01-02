// Budget and "what can you do" answers come from records, never from a model's
// guess about itself.
import { GROUPS, available, type Def, type Group } from "../tools/common";
import type { App, Turn } from "./turn";

export function budgetText(app: App, owner: boolean): string {
  const s = app.budget.summary();
  const usd = (n: number) => `$${(n / 1e6).toFixed(2)}`;
  if (!owner) return `i've got a shared ${usd(s.limit)} monthly AI cap.`;
  return `${usd(s.left)} left of ${usd(s.limit)} this month, ${usd(s.spendable)} spendable after the $1.25 buffer. images ${s.images}/${s.imageLimit}. (my own estimate, not the OpenAI invoice)`;
}

// Matches "breezy how much budget left?" and the ways people phrase it.
export function asksBudget(text: string): boolean {
  const q = text.toLowerCase().replace(/[?!.,]+/g, " ")
    .replace(/\b(hey |yo |ok |hmm+ )?breezy\b/g, " ").replace(/\bur\b/g, "your").replace(/\bu\b/g, "you").replace(/\s+/g, " ").trim();
  return q.length < 80 && (/^(what('?s| is) )?(your |the |my )?(monthly |remaining )?budget( (left|remaining|leftover))?$/.test(q)
    || /how much (of )?((your |the )?(budget|money|credit)|money) .*(left|remaining|spent|used)/.test(q)
    || /how much (budget|money|credit)? ?(do you|you) (have|got) (left|remaining)/.test(q)
    || /how much (have you|you have) spent/.test(q)
    || /(budget|money) (left|remaining)/.test(q)
    || /how many (images|pictures) (are |do you have )?left/.test(q)
    || /^show (your |the )?budget$/.test(q));
}

export const asksCapabilities = (text: string) => /^(hey |yo )?(breezy,? )?(help|what (can|do) (you|u) do|what are (your|ur) (features|capabilities))\??$/i.test(text.trim());

export function capabilityAnswer(defs: Def[], app: App, turn: Turn): string {
  const groups = new Set(defs.filter((d) => available(d, app, turn)).map((d) => d.group));
  const lines = [...groups].filter((g) => g !== "core").map((g) => `- ${GROUPS[g]}`);
  return `i can chat, ${GROUPS.core}, plus:\n${lines.join("\n")}\n\njust ask normally. anything sent or changed in your name waits for your button press.${turn.isOwner && !turn.isDM ? "\nDM me for owner-only stuff like running code or private search." : ""}`;
}
