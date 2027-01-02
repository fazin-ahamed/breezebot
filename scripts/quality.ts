// Credential-free replay. Compare request bytes using fixed speakers and scripted responses.
import { world, NETIC } from "../test/harness";
import { calculators, behavior } from "../src/core/adaptive";
import { recallScore } from "../src/auto/formulas";
import assert from "node:assert/strict";

const started = performance.now();
for (const d of calculators) {
  const [x, y, answer] = behavior.examples[d.name] ?? [];
  assert(Number.isFinite(answer) && Number.isFinite(x) && Number.isFinite(y));
  const r: any = await d.run({ x, y }, {} as any);
  assert(Math.abs(r.result - answer!) < 1e-6, "bad example " + d.name);
}
for (const y of [0, 0.1, 1]) {
  let last = -Infinity;
  for (let i = 0; i <= 100; i++) {
    const score = recallScore(i / 100, y);
    assert(Number.isFinite(score) && score > last && Math.abs(score - i / 100) <= 0.1, "unstable recall score");
    last = score;
  }
}
const w = await world(() => ({ text: "fixture reply" }));
for (const q of [
  "hey",
  "who is <@UJERRY003>?",
  "check this project deadline",
  "search slack for the demo",
  "read this thread",
  "find the repository",
  "what is the shop rate?",
]) {
  const r = await w.say(NETIC, "<@UBREEZY00> " + q);
  assert(r.reply.includes("fixture reply"));
}
const requests = w.sent.filter((x) => x.url.endsWith("/responses"));
assert.equal(requests.length, 7);
const bytes = requests.reduce((n, x) => n + Buffer.byteLength(JSON.stringify(x.body)), 0);
const ms = Math.round(performance.now() - started);
const rss = process.resourceUsage().maxRSS;
assert(ms < 20000 && rss < 245760 && bytes < 65000, JSON.stringify({ bytes, ms, rss }));
console.log(JSON.stringify({ bytes, ms, rss }));
