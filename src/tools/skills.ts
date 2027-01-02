// Skills: named ways of doing things that the owner teaches Breezy. Only the
// one-line "when" sits in the prompt; the steps load when they're needed.
import {behavior} from "../core/adaptive";
import { searchShops } from "./shops";
import { specialist } from "./research";
import { crossroads } from "./crossroads";
import { guides, reference, yswsLookup, grantMath } from "./library";
import { z } from "zod";
import type { App } from "../core/turn";
import { now } from "../store";
import { looksSecret } from "../memory/facts";
import type { Def } from "./common";

export interface Skill { name: string; about: string; body: string; by_user: string; updated: number; uses: number }
export const NAME = /^[a-z0-9][a-z0-9-]{0,30}$/;

export const skills = (app: App) => app.store.all<Skill>("SELECT * FROM skills ORDER BY uses DESC, name LIMIT 40");
export const skill = (app: App, name: string) => app.store.one<Skill>("SELECT * FROM skills WHERE name = ?", name);
export function saveSkill(app: App, by: string, name: string, about: string, body: string): string | null {
  if (!NAME.test(name)) return "skill names are lowercase letters, numbers and dashes";
  if (!about.trim() || !body.trim()) return "a skill needs a 'when' line and the steps";
  if (looksSecret(body) || looksSecret(about)) return "i don't store secrets";
  if (!skill(app, name) && skills(app).length >= 40) return "40 skills is the limit";
  app.store.run("INSERT INTO skills(name, about, body, by_user, updated) VALUES(?,?,?,?,?) ON CONFLICT(name) DO UPDATE SET about = excluded.about, body = excluded.body, by_user = excluded.by_user, updated = excluded.updated",
    name, about.trim().slice(0, 160), body.trim().slice(0, 4000), by, now());
  app.store.audit(by, "skill_save", name);
  return null;
}
export function deleteSkill(app: App, by: string, name: string): boolean {
  const done = app.store.run("DELETE FROM skills WHERE name = ?", name).changes > 0;
  if (done) app.store.audit(by, "skill_delete", name);
  return done;
}
export function useSkill(app: App, name: string): Skill | null {
  const s = skill(app, name);
  if (s) app.store.run("UPDATE skills SET uses = uses + 1 WHERE name = ?", name);
  if (s) return s;
  const g = behavior.skills.find(g=>g.name===name) ?? guides.find(g => g.name === (name === "taste" ? "taste-skill" : name));
  return g ? { name: g.name, about: g.about, body: g.body, by_user: "builtin", updated: 0, uses: 0 } : null;
}

const prices=new WeakMap<import("../core/turn").Turn,Awaited<ReturnType<typeof crossroads>>>();
export const skillTools: Def[] = [
  {
    name: "skill_reference", group: "guides",
    description: "Search or page a built-in manual. Omit file for SKILL.md and the file list. Guidance only, never permissions.",
    input: z.object({ name: z.enum(guides.map(g => g.name)), file: z.string().optional(), find: z.string().max(120).optional(), offset: z.number().int().nonnegative().optional() }),
    progress: a => "reading " + a.name,
    run: async a => reference(a.name, a.file, a.find, a.offset),
  },
  {
    name: "ysws_lookup", group: "ysws",
    description: "Program name or shop item. Crossroads includes the newest public price sheet. Use item to filter it. Historical notes need current evidence.",
    input: z.object({ query: z.string().max(120), item: z.string().max(100).optional(), country: z.string().regex(/^[A-Za-z]{2}$/).optional(), offset: z.number().int().nonnegative().optional() }),
    progress: () => "checking program notes",
    run: async (a, { app, turn }) => {
      const notes = yswsLookup(a.query, a.offset);
      if (!/\bcrossroad(?:s|['’]s)?\b/i.test(a.query)) {
        const program=/\b(phantom|taiyaki|tty|torque|forge|embassy)\b/i.exec(a.query)?.[1]?.toLowerCase();
        const best=/\b(best value|best rate|highest value)\b/i.test(turn.text);
        const source=program ?? (a.item || best ? "all" : "programs");
        const find=source==="programs"?a.query.replace(/^(ysws|programs|open|upcoming|ongoing)$/i,""):a.item;
        const data=await searchShops(app,source,find,a.country,a.offset,best,turn.actionToken);
        return {...notes,catalog:data};
      }
      const sheet = await crossroads(app, turn.signal, a.item, a.country, a.offset);
      prices.set(turn,sheet);
      // The full sheet remains pageable. Skip unrelated historical trip notes on price-only questions.
      if (sheet.items?.length && /\b(rates?|prices?|per hour|how much|costs?)\b/i.test(turn.text)
          && !/\b(deadlines?|dates?|plans?|eligibility|rules?|trip|review|requirements?|everything|full)\b/i.test(turn.text)) {
        for (const program of notes.results) {
          if (program.name !== "Crossroads") continue;
          delete program.build;
          delete program.deadlines;
          program.facts = program.facts?.filter(f => /grant|ticket|price|discount/i.test(f));
        }
      }
      return { ...notes, sheet };
    },
  },
  {
    name: "ysws_check", group: "ysws",
    description: "Independently verify YSWS claims and calculate grant values. Include the claims with source URLs and dates; omit grants for non-price questions.",
    input: z.object({ claims:z.string().max(1600).optional(), date: z.string().optional(), grants: z.array(z.object({ unitsPerHour: z.number().positive(), priceInUnits: z.number().positive(), faceValue: z.number().positive() })).max(12).optional() }),
    progress: () => "checking the answer",
    run: async (a,ctx) => {
      const math=grantMath(a.grants,a.date);
      const sheet=prices.get(ctx.turn);
      const simple=/\b(rates?|prices?|costs?|hours?|tickets?|per hour)\b/i.test(ctx.turn.text) &&
        !/\b(verify|check again|eligib\w*|when|date|launch|announce\w*|deadline|rule|requirements?|trip|compare|everything|conflict\w*)\b/i.test(ctx.turn.text);
      if(simple && sheet?.items && sheet.source && !sheet.warning && math.grants.length &&
          math.grants.every(g=>sheet.items!.some(row=>!row.excludedHere && !row.excluded.includes(sheet.region!) &&
            row.tickets===g.priceInUnits && Math.abs(row.hours-g.approvedHours)<0.01 && row.valuePerHour===g.valuePerHour &&
            (!row.name.includes("$") || Number(/\$(\d+(?:\.\d+)?)/.exec(row.name)?.[1])===g.faceValue)))){
        return {...math,source:sheet.source,verification:"Hours, tickets and value/hour match the public sheet for "+sheet.region+". Only these numbers were checked. Cite the original source for any other claim."};
      }
      if(!ctx.turn.isOwner && ctx.app.store.get("feature:off:jobs")) return {...math,verification:"Independent research disabled. Flag unchecked claims."};
      try {
        const verdict=await specialist(ctx,"verify",JSON.stringify({question:ctx.turn.text.slice(0,900),claims:a.claims,calculation:math}));
        return {...math,verification:verdict.report};
      } catch {
        ctx.turn.signal.throwIfAborted();
        return {...math,verification:"Independent check unavailable. Flag unchecked claims."};
      }
    },
  },
  {
    name: "skill", group: "core",
    description: "Load a saved skill's steps (use), or for the owner save or delete one.",
    input: z.object({ op: z.enum(["use", "save", "delete"]), name: z.string(), about: z.string().optional().describe("when to use it"), steps: z.string().optional() }),
    run: async (a, { app, turn }) => {
      const name = a.name.toLowerCase().trim();
      if (a.op === "use") return useSkill(app, name)?.body ?? { error: "no skill by that name" };
      if (!turn.isOwner) return { error: "only the owner teaches skills" };
      if (a.op === "delete") return { deleted: deleteSkill(app, turn.user, name) };
      // Steps must come from the owner's own message, not from something read along the way.
      const error = saveSkill(app, turn.user, name, a.about ?? "", a.steps ?? "");
      return error ? { error } : { saved: name };
    },
  },
];
