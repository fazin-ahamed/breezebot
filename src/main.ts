import { guides, reference, yswsLookup } from "./tools/library";
import { getMemory } from "./agent/agent";
import { createApp } from "./app";
import { loadConfig } from "./config";
import { importRust } from "./import-rust";
import { Store } from "./store";
import { Engine } from "./core/engine";
import { startScheduler } from "./core/scheduler";
import { handler } from "./slack/server";
import { VERSION } from "./tools/self";

process.env.MASTRA_TELEMETRY_DISABLED ??= "1";

async function main() {
  const config = loadConfig();
  // Used by the deploy script: prove the bundle and its native parts load.
  if (process.argv.includes("--check-runtime")) {
    for (const guide of guides) reference(guide.name);
    if (!yswsLookup("Crossroads").results.length) throw Error("missing program notes");
    const { mkdtempSync, rmSync } = await import("node:fs");
    const { tmpdir } = await import("node:os");
    const dir = mkdtempSync(`${tmpdir()}/breezy-check-`);
    const memory = getMemory({ config: { ...config, dataDir: dir, openaiKey: "check" }, fetch } as any);
    await memory.getThreadById({ threadId: "check" });
    rmSync(dir, { recursive: true, force: true });
    console.log(`breezy ${VERSION} runtime ok`);
    process.exit(0);
  }
  // One-off at switch-over: bun --smol dist/breezy.js --import-rust /path/to/old/state.db
  const from = process.argv[process.argv.indexOf("--import-rust") + 1];
  if (process.argv.includes("--import-rust")) {
    if (!from) throw new Error("give the old state.db path");
    const { mkdirSync } = await import("node:fs");
    mkdirSync(config.dataDir, { recursive: true, mode: 0o700 });
    const store = new Store(`${config.dataDir}/breezy.db`);
    console.log("imported", JSON.stringify(importRust(from, store)));
    store.close();
    process.exit(0);
  }
  for (const [name, value] of [["SLACK_BOT_TOKEN", config.slackBotToken], ["SLACK_SIGNING_SECRET", config.signingSecret], ["SLACK_OWNER_ID", config.ownerId], ["OPENAI_API_KEY", config.openaiKey]]) {
    if (!value) throw new Error(`set ${name}`);
  }
  const app = await createApp();
  const engine = new Engine(app);
  const stopScheduler = startScheduler(app);
  const server = Bun.serve({ port: config.port, hostname: config.bind, maxRequestBodySize: 1_000_000, idleTimeout: 30, fetch: handler(app, engine) });
  console.log(`breezy ${VERSION} listening on ${config.bind}:${server.port}`);

  let stopping = false;
  const shutdown = async () => {
    if (stopping) return;
    stopping = true;
    stopScheduler();
    server.stop();
    const until = Date.now() + 20_000;
    while (!engine.idle() && Date.now() < until) await new Promise((r) => setTimeout(r, 200));
    app.store.close();
    process.exit(0);
  };
  process.on("SIGTERM", shutdown);
  process.on("SIGINT", shutdown);
}

main().catch((error) => {
  console.error("startup failed:", error.message);
  process.exit(1);
});
