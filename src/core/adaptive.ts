import { z } from "zod";
import settings from "../auto/behavior.json";
import * as formulas from "../auto/formulas";
import type { Def } from "../tools/common";

const config = settings as {
  recallLimit: number;
  style: string;
  radius: number;
  chart: string;
  routes: Record<string, string[]>;
  tips: Record<string, string>;
  skills: { name: string; tools: string[] }[];
  examples: Record<string, number[]>;
};
export const behavior = {
  ...config,
  skills: config.skills.map((s) => ({
    ...s,
    about: "When using " + s.tools.join(" then ").replaceAll("_", " "),
    body: "Follow relevant read steps only. " + s.tools.join(" then ") + ". Cite evidence and flag uncertainty.",
  })),
};
export const matchesRoute = (name: string, text: string) =>
  behavior.routes[name]?.some((t) => text.toLowerCase().includes(t)) ?? false;
export const activeTip = (text: string) => Object.entries(behavior.tips).find(([k]) => text.toLowerCase().includes(k))?.[1];
export const calculators: Def[] = Object.entries(formulas)
  .filter(([name]) => name.startsWith("calc_"))
  .map(([name, fn]) => ({
    name,
    group: "core",
    description: name.slice(5).replaceAll("_", " ") + ". Example x,y,result " + JSON.stringify(behavior.examples[name]),
    input: z.object({ x: z.number().finite(), y: z.number().finite() }),
    run: async ({ x, y }) => {
      const result = fn(x, y);
      return Number.isFinite(result) ? { result } : { error: "undefined for these inputs" };
    },
  }));
