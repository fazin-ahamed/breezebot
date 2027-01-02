import { test, expect } from "bun:test";
import { protectedPath, testScript, openPr } from "../src/tools/self";
import { improvement } from "../src/core/improve";
import { queueRelease } from "../src/core/releases";
import { world, NETIC } from "./harness";
import { now } from "../src/store";
import { calculators } from "../src/core/adaptive";

test("self edits cannot write deployment, tests or permission checks", () => {
  for (const path of [
    "src/tools/self.ts",
    "deploy/controller.py",
    "src/budget.ts",
    "src/core/access.ts",
    "src/tools/../../.env",
    "src/agent/hi'$(pwd)",
    "test/core.test.ts",
    "src/slack/verify.ts",
    "src/admin/api.ts",
    "src/tools/github.ts",
  ])
    expect(protectedPath(path)).toBe(true);
  const script = testScript(
    "fazin-ahamed/breezebot",
    "1".repeat(40),
    [{ path: "src/auto/behavior.json", content: "{}" }],
    "",
  );
  expect(script).toContain("git write-tree");
  expect(script).toContain("breezy-worker env -i");
  expect(script).toContain("set -euo pipefail");
  expect(script).toContain("scripts/quality.ts");
});
test("stale branches and untested content cannot open a PR", async () => {
  const { app } = await world();
  const head = "1".repeat(40);
  let calls = 0;
  app.fetch = (async (url: string) => {
    calls++;
    if (url.includes("ref/heads")) return Response.json({ object: { sha: head } });
    if (url.endsWith("trees")) return Response.json({ sha: "2".repeat(40) });
    return Response.json({ tree: { sha: head } });
  }) as any;
  const fix = { repo: "fazin-ahamed/breezebot", base: "main", sha: "old", testedTree: head, files: [] };
  await expect(openPr(app, fix, "test", "test")).rejects.toThrow("branch moved");
  await expect(openPr(app, { ...fix, sha: head }, "test", "test")).rejects.toThrow("differs");
  expect(calls).toBe(4);
  app.store.put("release:off", true);
  expect(queueRelease(app, "a", "b", "c", 1)).toBe(false);
});
test("learning uses aggregates and ignores one-offs, raw text and unknown tools", async () => {
  const { app } = await world();
  const raw = JSON.stringify({ tips: {}, skills: [] });
  for (let i = 0; i < 3; i++) {
    expect(improvement(app, raw)).toBeNull();
    app.store.run(
      "INSERT INTO turns(id,user,channel,tools,at,status,cost) VALUES(?,?,?,?,?,'ok',?)",
      String(i),
      NETIC,
      "secret channel",
      JSON.stringify(["search_slack", "search_slack", "search_slack"]),
      now(),
      1200,
    );
  }
  const patch = improvement(app, raw)!;
  expect(patch.next).not.toContain("secret channel");
  expect(patch.next).not.toContain(NETIC);
  expect(JSON.parse(patch.next).tips.slack).toContain("reuse");
  expect(improvement(app, patch.next)).toBeNull();
});
test("pure calculator refuses invalid division", async () => {
  const d = calculators.find((d) => d.name === "calc_grant_hours")!;
  expect(await d.run({ x: 230, y: 30 }, {} as any)).toEqual({ result: 230 / 30 });
  expect(await d.run({ x: 230, y: 0 }, {} as any)).toHaveProperty("error");
});
