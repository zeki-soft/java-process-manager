import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { releaseVersion, sourceVersions } from "./release-version.mjs";

const generator = fileURLToPath(new URL("./generate-latest-json.mjs", import.meta.url));
const current = sourceVersions()["Cargo.toml"];

test("タグとソースの版が同じときだけ、版を返す", () => {
  assert.equal(releaseVersion(`v${current}`), current);
  assert.equal(releaseVersion("v1.2.3-rc.1", { a: "1.2.3-rc.1" }), "1.2.3-rc.1");
  assert.throws(() => releaseVersion("v0.2.0", { "Cargo.toml": "0.1.0" }), /Cargo\.toml/);
  assert.throws(() => releaseVersion("v0.2.0", { "Cargo.toml": "0.2.0", "package.json": "0.1.0" }), /package\.json/);
  for (const tag of [undefined, "", "main", "0.2.0", "v0.2", "v0.2.0 "]) {
    assert.throws(() => releaseVersion(tag, {}), /タグは/);
  }
});

test("更新情報に、確かめた版とインストーラーのURLを書く", (t) => {
  const folder = mkdtempSync(path.join(tmpdir(), "jpm-release-"));
  t.after(() => rmSync(folder, { recursive: true }));
  const generate = (tag, installerVersion, name = "Java.Process.Manager") => {
    const installer = path.join(folder, `${name}_${installerVersion}_x64-setup.exe`);
    writeFileSync(`${installer}.sig`, "signature\n");
    const out = path.join(folder, "latest.json");
    const args = ["--installer", installer, "--signature", `${installer}.sig`, "--repo", "owner/repo", "--tag", tag, "--out", out];
    const result = spawnSync(process.execPath, [generator, ...args], { encoding: "utf8" });
    return { status: result.status, stderr: result.stderr, out };
  };
  const { status, stderr, out } = generate(`v${current}`, current);
  assert.equal(status, 0, stderr);
  const manifest = JSON.parse(readFileSync(out, "utf8"));
  assert.equal(manifest.version, current);
  assert.deepEqual(manifest.platforms["windows-x86_64"], {
    signature: "signature",
    url: `https://github.com/owner/repo/releases/download/v${current}/Java.Process.Manager_${current}_x64-setup.exe`,
  });
  assert.notEqual(generate("v99.0.0", "99.0.0").status, 0);
  assert.notEqual(generate(`v${current}`, "99.0.0").status, 0);
  assert.notEqual(generate(`v${current}`, current, "Java Process Manager").status, 0);
});
