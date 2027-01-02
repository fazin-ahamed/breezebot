import { readFileSync, realpathSync } from "node:fs";
import type { App } from "./turn";
import { now } from "../store";
export const automatedPaths = ["src/auto/behavior.json", "src/auto/formulas.ts"];
// Route only instructions from the authenticated owner. Older messages can
// establish the subject of a follow-up, never authorize the action themselves.
export function selfEditRequest(text: string, prior: string[] = []) {
  const own =
    /\b(?:breezebot|self[- ]?(?:edit|modif\w*|fix)|(?:ur|your)(?: ?self| (?:own )?(?:source|code|repo|bot|output filter|harness)))\b/i;
  if (
    /\b(?:don['’]?t|do not|never|without|explain|how (?:do|can|would)|why|can (?:u|you) (?:edit|modify) (?:ur|your) (?:own )?(?:source )?code[?.! ]*$)/i.test(
      text,
    )
  )
    return false;
  if (!/\b(?:ed+it|modify|patch|change|fix|implement|push|commit|update|ship|open (?:a )?pr)\b/i.test(text)) return false;
  return (
    own.test(text) ||
    (/\b(?:the (?:ed+it|fix|patch|changes?)|(?:push|commit|ship|fix|patch|ed+it) (?:it|that|this)|open (?:a )?pr)\b/i.test(
      text,
    ) &&
      prior.some((s) => own.test(s) && /\b(?:code|source|repo|ed+it|patch|modify|breezebot)\b/i.test(s)))
  );
}

export function releaseState() {
  try {
    return JSON.parse(readFileSync("/opt/breezy/release-state.json", "utf8"));
  } catch {
    return null;
  }
}
export function queueRelease(app: App, base: string, head: string, tree: string, pr: number) {
  if (app.store.get("release:off") || app.store.get("auto_fix:off")) return false;
  app.store.put("release:request", { base, head, tree, pr, at: now() }, 30 * 60000);
  return true;
}
export function localSource(path: string, base: string) {
  const root = "/opt/breezy/source";
  if (!/^(src|test)\/[a-zA-Z0-9_./-]+\.(ts|js|json|css|html)$/.test(path) || path.includes("..")) return null;
  try {
    const file = realpathSync(root + "/" + path);
    if (file !== root + "/" + path) return null;
    const ref = root + "/.git/HEAD";
    const before = readFileSync(ref, "utf8").trim();
    if (before !== base) return null;
    const data = readFileSync(file, "utf8");
    return readFileSync(ref, "utf8").trim() === base ? data : null;
  } catch {
    return null;
  }
}
