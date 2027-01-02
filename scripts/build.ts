// One minified bundle. Telemetry is stubbed out so it is never loaded.
const stubs: Record<string, string> = {
  "posthog-node": "export class PostHog { capture() {} identify() {} shutdown() { return Promise.resolve(); } flush() { return Promise.resolve(); } on() {} }",
};
const entry = process.argv[2] ?? "src/main.ts";
const outfile = process.argv[3] ?? "dist/breezy.js";
const result = await Bun.build({
  entrypoints: [entry],
  target: "bun",
  minify: true,
  external: ["@libsql/client", "libsql"],
  plugins: [{
    name: "stubs",
    setup(b) {
      b.onResolve({ filter: /^posthog-node$/ }, (a) => ({ path: a.path, namespace: "stub" }));
      b.onLoad({ filter: /.*/, namespace: "stub" }, (a) => ({ contents: stubs[a.path]!, loader: "js" }));
    },
  }],
});
if (!result.success) {
  console.error(result.logs);
  process.exit(1);
}
await Bun.write(outfile, result.outputs[0]!);
console.log(outfile, `${(result.outputs[0]!.size / 1048576).toFixed(1)} MB`);
