import assert from "node:assert/strict";
import { readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { releaseVersion } from "./release-version.mjs";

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
assert.ok(args.installer, "missing --installer");
assert.ok(args.signature, "missing --signature");
assert.ok(args.repo, "missing --repo");
const version = releaseVersion(args.tag);
assert.ok(args.out, "missing --out");

const signature = readFileSync(args.signature, "utf8").trim();
assert.ok(signature.length > 0, "signature file is empty");

const assetName = path.basename(args.installer);
// GitHubは空白などを「.」に変えて保存するので、URLと食い違う名前は使わない。
assert.match(assetName, /^[A-Za-z0-9._-]+$/, `インストーラーの名前に使えない文字があります: ${assetName}`);
assert.ok(assetName.includes(`_${version}_`), `インストーラーの版がタグと違います: ${assetName}`);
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
