import { readFileSync, realpathSync } from "node:fs";
import type { App } from "./turn";
import { now } from "../store";
export const automatedPaths = ["src/auto/behavior.json", "src/auto/formulas.ts"];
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
