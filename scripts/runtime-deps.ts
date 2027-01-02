// Copies the native libsql packages the bundle loads at run time, offline,
// exactly as installed here.
import { cpSync, existsSync, readFileSync } from "node:fs";
import { join } from "node:path";

const out = process.argv[2];
if (!out) throw new Error("give a target directory");
const seen = new Set<string>();
function copy(name: string) {
  const from = join("node_modules", name);
  // Type packages and the musl build are never loaded on Nest (glibc).
  if (seen.has(name) || !existsSync(from) || /^@types\/|^undici-types$|-musl$/.test(name)) return;
  seen.add(name);
  cpSync(from, join(out!, "node_modules", name), { recursive: true, dereference: true });
  const pkg = JSON.parse(readFileSync(join(from, "package.json"), "utf8"));
  for (const dep of Object.keys({ ...pkg.dependencies, ...pkg.optionalDependencies, ...pkg.peerDependencies })) copy(dep);
}
copy("@libsql/client");
copy("libsql");
console.log([...seen].join(" "));
