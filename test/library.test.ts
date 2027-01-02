import { crossroads, parseSheet } from "../src/tools/crossroads";
import { expect, test } from "bun:test";
import { catalog, guideFor, guides, grantMath, reference, yswsLookup } from "../src/tools/library";
import { deleteSkill, saveSkill, skills, useSkill } from "../src/tools/skills";
import { NETIC, OWNER, world } from "./harness";

test("each built-in routes from plain English and every upstream manual is readable", () => {
  const cases: Record<string, string> = {
    ysws: "what is crossroad’s rates?",
    "taste-skill": "redesign my portfolio",
    "topic-summaries": "what did i miss?",
    github: "review my PR",
    "mermaid-diagrams": "draw a sequence diagram",
    unslop: "make it sound less robotic",
    "agent-browser": "test this website",
    agentmail: "check my inbox",
    voice: "transcribe this",
    wrangler: "cloudflare workers",
    "67ify": "67ify this",
  };
  expect(guides).toHaveLength(11);
  for (const { name } of guides) {
    expect(guideFor(cases[name]!)?.name).toBe(name);
    expect(guideFor("!skill " + name)?.name).toBe(name);
    for (const file of reference(name).files) expect(reference(name, file).excerpt.length).toBeGreaterThan(10);
  }
  expect(guideFor("hey how are u?")).toBeUndefined();
  expect(guideFor("what's the deadline for Snowglobe?")?.name).toBe("ysws");
  expect(guideFor("the deadline is Tuesday")).toBeUndefined();
  expect(reference("taste-skill").next).toBe(2800);
  expect(reference("taste-skill", "SKILL.md", "typography").excerpt.toLowerCase()).toContain("typography");
  expect(() => reference("github", "../../LICENSE")).toThrow();
  expect(() => reference("../")).toThrow();
});

test("program data is dated, paginated, and grant arithmetic uses full precision", () => {
  expect(yswsLookup("").total).toBe(70);
  expect(yswsLookup("").next).toBe(4);
  const data = yswsLookup("Crossroads");
  expect(data.total).toBe(1);
  expect(data.results[0]?.asOf).toBe("2026-12-08");
  expect(data.results[0]?.facts?.join(" ")).toContain("230 tickets");
  expect(data.warning).toContain("Historical");
  expect(grantMath([{ unitsPerHour: 30, priceInUnits: 230, faceValue: 50 }]).grants[0]).toMatchObject({
    approvedHours: 7.6667,
    valuePerHour: 6.52,
  });
  expect(() => grantMath([{ unitsPerHour: 0, priceInUnits: 230, faceValue: 50 }])).toThrow();
});

test("owner overrides win, deleting restores the built-in and ordinary turns stay small", async () => {
  const w = await world();
  expect(useSkill(w.app, "taste")?.name).toBe("taste-skill");
  expect(saveSkill(w.app, OWNER, "unslop", "when editing", "do a line edit")).toBeNull();
  expect(catalog(w.app)).toHaveLength(11);
  expect(skills(w.app)).toHaveLength(1);
  expect(useSkill(w.app, "unslop")?.body).toBe("do a line edit");
  deleteSkill(w.app, OWNER, "unslop");
  expect(useSkill(w.app, "unslop")?.by_user).toBe("builtin");
  expect((await w.say(NETIC, "<@UBREEZY00> !skills")).reply).toContain("taste-skill");
  await w.say(NETIC, "<@UBREEZY00> what color is the sky?");
  const first = w.sent.at(-1)!.body;
  expect(first.tools.map((t: any) => t.name)).not.toContain("skill_reference");
  expect(first.tools.map((t: any) => t.name)).not.toContain("ysws_lookup");
  await w.say(NETIC, "<@UBREEZY00> make a landing page");
  const last = w.sent.at(-1)!.body;
  expect(last.tools.map((t: any) => t.name)).toContain("skill_reference");
  expect(JSON.stringify(last)).toContain("Skill taste-skill");
  expect(JSON.stringify(last)).not.toContain(reference("taste-skill").excerpt.slice(0, 200));
});

test("checked program answer reserves the last step and does not repeat the check", async () => {
  const w = await world([
    { tool: "ysws_lookup", args: { query: "Crossroads" } },
    { tool: "search_slack", args: { query: "crossroads rates" } },
    { tool: "ysws_check", args: { grants: [{ unitsPerHour: 30, priceInUnits: 230, faceValue: 50 }] } },
    { tool: "search_slack", args: {query:"Crossroads independent check"} },
    { text: "price not independently confirmed" },
    { text: "7.67 hours, $6.52/h" },
  ]);
  const result = await w.say(NETIC, "<@UBREEZY00> what are Crossroads rates?");
  expect(result.reply).toContain("6.52");
  expect(w.sent[2]!.body.tools.map((t: any) => t.name)).toEqual(["ysws_check"]);
  expect(w.sent[3]!.body.tools.map((t:any)=>t.name)).not.toContain("background_job");
  expect(JSON.stringify(w.sent[5]!.body.input)).toContain("7.6667");
  expect(JSON.stringify(w.sent[5]!.body.input)).toContain("price not independently confirmed");
  expect(w.sent[5]!.body.tools ?? []).toHaveLength(0);
});

test("public price sheet uses the latest date, checks regions, caches reads and labels fallback", async () => {
  const { app } = await world();
  const sheet =
    'item,hours_after,excluded_countries,tickets_after,US $/hour,IN $/hour\n"PC parts, grant",7.67,AE BR,230,6.52,6.12';
  expect(() => parseSheet("invalid csv")).toThrow();
  const requests: string[] = [];
  app.fetch = (async (url: string) => {
    requests.push(url);
    if (requests.length > 2) throw Error("offline");
    return url.endsWith("planning")
      ? Response.json([
          { name: "shop-price-per-hour-2026-12-10.csv" },
          { name: "shop-price-per-hour-2026-11-23.csv" },
          { name: "../secrets.csv" },
        ])
      : new Response(sheet);
  }) as unknown as typeof fetch;
  const signal = new AbortController().signal;
  const latest = await crossroads(app, signal, "PC", "in");
  expect(latest.source).toContain("2026-12-10");
  expect(latest.items?.[0]).toMatchObject({ valuePerHour: 6.12, excludedHere: false, tickets: 230 });
  const second = await crossroads(app, signal, "PC", "AE");
  expect(second.items?.[0]?.excludedHere).toBe(true);
  expect(second.items?.[0]?.valuePerHour).toBeUndefined();
  expect(requests).toHaveLength(2);
  const key = "ysws:crossroads:sheet";
  app.store.put(key, { ...app.store.get<object>(key)!, checked: Date.now() - 3_600_000 });
  const stale = await crossroads(app, signal);
  expect(stale.warning).toContain("Refresh failed");
  expect(stale.items?.[0]?.name).toBe("PC parts, grant");
  expect(requests).toHaveLength(3);
});
