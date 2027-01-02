import { expect, test } from "bun:test";
import { effort } from "../src/agent/agent";
import { pauseIdleVm, runInVm, setCli, VM_IDLE_MS } from "../src/tools/sandbox";
import { NETIC, world } from "./harness";

test("routine questions use Terra, deliberate work still gets Sol", async () => {
  const { app } = await world();
  for (const text of [
    "what's the shop rate?",
    "why does this say 230?",
    "who is <@UJERRY003>?",
    "read https://example.org/",
  ]) {
    expect(effort(app, text).model).toBe(app.config.quickModel);
  }
  expect(effort(app, "compare these approaches").model).toBe(app.config.model);
  expect(effort(app, "debug this race condition").reasoning).toBe("medium");
  expect(effort(app, "design a database").model).toBe(app.config.model);
  app.budget.behindPace = () => true;
  expect(effort(app, "compare these approaches").model).toBe(app.config.quickModel);
  expect(effort(app, "diagnose this deadlock").model).toBe(app.config.model);
});

test("model explanation is free, and deferred schemas can be loaded", async () => {
  const w = await world([{ tool: "load_tools", args: { groups: ["core"] } }, { text: "done" }]);
  const status = await w.say(NETIC, "breezy why does it always use sol?");
  expect(status.reply).toContain(w.app.config.quickModel);
  expect(status.reply).toContain(w.app.config.model);
  expect(w.sent).toHaveLength(0);
  await w.say(NETIC, "<@UBREEZY00> why does this cost 230 tickets?");
  const [first, next] = w.sent;
  expect(first!.body.model).toBe(w.app.config.quickModel);
  expect(first!.body.tools.map((t: any) => t.name)).not.toContain("read_file");
  expect(next!.body.tools.map((t: any) => t.name)).toContain("read_file");
  expect(next!.body.tools.map((t: any) => t.name)).not.toContain("private_search");
});

test("idle pause renews after work, skips busy or replaced runs and only pauses once", async () => {
  const { app } = await world();
  app.config.instaboxMachine = "m_fixture";
  app.config.instaboxKey = "fixture";
  const vm = {
    id: "m_fixture",
    template: { id: "agent-browser" },
    spec: { vcpus: 4, memMiB: 8192 },
    state: "suspended",
    runStartedAt: "run1",
    lastActivityAt: "",
  };
  const ops: string[] = [];
  setCli(async (op, args) => {
    ops.push(op);
    if (op === "resume") vm.state = "running";
    if (op === "pause") vm.state = "suspended";
    if (op === "exec") {
      expect(Number(args[args.indexOf("--timeout")+1])).toBeLessThanOrEqual(600);
      await pauseIdleVm(app, Date.now() + 2 * VM_IDLE_MS);
      return { data: { exitCode: 0 }, ok: true };
    }
    return { data: { ...vm }, ok: true };
  });
  try {
    await runInVm(app, "true", {timeout:600});
    const first = app.store.get("vm:idle");
    expect(first.due - Date.now()).toBeGreaterThan(VM_IDLE_MS - 1000);
    await pauseIdleVm(app, first.due - 1);
    app.store.put("vm:idle", { ...first, due: 0 });
    await runInVm(app, "true");
    const due = app.store.get("vm:idle").due;
    await pauseIdleVm(app, due - 1);
    expect(ops).toEqual(["get", "resume", "exec", "get", "exec"]);
    vm.lastActivityAt = new Date(due - 1000).toISOString();
    await pauseIdleVm(app, due);
    expect(vm.state).toBe("running");
    await pauseIdleVm(app, due + VM_IDLE_MS);
    await pauseIdleVm(app, due + VM_IDLE_MS);
    expect(ops.filter((op) => op === "pause")).toHaveLength(1);
    await runInVm(app, "true");
    vm.runStartedAt = "run2";
    await pauseIdleVm(app, due + VM_IDLE_MS);
    expect(vm.state).toBe("running");
    expect(app.store.get("vm:idle")).toBeNull();
  } finally {
    setCli(null);
  }
});

test("reaction chatter stays quiet and a pointer picks that speaker's question", async () => {
  const w = await world();
  const first = await w.say(NETIC, "<@UBREEZY00> how many tickets per hour?");
  const thread = first.ts;
  for (const text of ["holy what", "those are good rates"]) {
    expect((await w.say(NETIC, text, { thread })).posts).toHaveLength(0);
  }
  w.channels.CGENERAL1!.messages.push(
    { ts: "1000002.1", thread_ts: thread, user: "UOWNER001", text: "PC parts grants?? from when??" },
    { ts: "1000002.2", thread_ts: thread, user: NETIC, text: "any monitors too?" },
  );
  await w.say("UOWNER001", "<@UBREEZY00> ^^", { thread });
  const input = JSON.stringify(w.sent.at(-1)!.body.input);
  expect(input).toContain("Answer my earlier question: PC parts grants?? from when??");
  expect(input).not.toContain("Answer my earlier question: any monitors too?");
});
