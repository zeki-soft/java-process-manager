import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");

/** ビルドした実行ファイルが名乗る版と、画面のパッケージの版。 */
export function sourceVersions() {
  const cargo = readFileSync(path.join(root, "Cargo.toml"), "utf8");
  const section = cargo.split(/^\[/m).find((text) => text.startsWith("workspace.package]")) ?? "";
  return {
    "Cargo.toml": section.match(/^version\s*=\s*"([^"]+)"/m)?.[1],
    "apps/desktop/package.json": JSON.parse(readFileSync(path.join(root, "apps/desktop/package.json"), "utf8")).version,
  };
}

/**
 * タグが示す版を返す。ソースの版と違えば止める。違う版で公開すると、更新した後も
 * 同じ更新が出続ける。
 */
export function releaseVersion(tag, versions = sourceVersions()) {
  const version = /^v(\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?)$/.exec(tag ?? "")?.[1];
  assert.ok(version, `タグは v0.2.0 の形にしてください: ${tag}`);
  for (const [file, actual] of Object.entries(versions)) {
    assert.equal(actual, version, `タグ ${tag} と ${file} の版（${actual}）が違います`);
  }
  return version;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  console.log("Release version:", releaseVersion(process.argv[2]));
}
