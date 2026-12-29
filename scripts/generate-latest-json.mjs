import assert from "node:assert/strict";
import { readFileSync, writeFileSync } from "node:fs";
import path from "node:path";

function parseArgs(argv) {
  const args = {};
  for (let i = 0; i < argv.length; i++) {
    const key = argv[i];
    if (key.startsWith("--")) {
      args[key.slice(2)] = argv[i + 1];
      i++;
    }
  }
  return args;
}

const args = parseArgs(process.argv.slice(2));
const version = (args.version ?? "").replace(/^v/, "");
assert.ok(version, "missing --version");
assert.ok(args.installer, "missing --installer");
assert.ok(args.signature, "missing --signature");
assert.ok(args.repo, "missing --repo");
assert.ok(args.tag, "missing --tag");
assert.ok(args.out, "missing --out");

const signature = readFileSync(args.signature, "utf8").trim();
assert.ok(signature.length > 0, "signature file is empty");

const assetName = path.basename(args.installer);
const url = `https://github.com/${args.repo}/releases/download/${encodeURIComponent(args.tag)}/${encodeURIComponent(assetName)}`;

const manifest = {
  version,
  notes: args.notes || `Java Process Manager v${version}`,
  pub_date: new Date().toISOString(),
  platforms: {
    "windows-x86_64": {
      signature,
      url,
    },
  },
};

writeFileSync(args.out, `${JSON.stringify(manifest, null, 2)}\n`, "utf8");
console.log("Generated updater manifest:", args.out, "->", url);
