import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readdirSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const output = path.resolve(root, "..", "..", "target", "release", "bundle", "nsis");
const pubkey = process.env.JPM_UPDATER_PUBKEY?.trim();
assert.ok(pubkey, "環境変数 JPM_UPDATER_PUBKEY に、更新用の公開鍵を設定してください");

// 署名するときにも、設定の公開鍵が要る。鍵をリポジトリに書かずに済むよう、ここで足す。
const folder = mkdtempSync(path.join(tmpdir(), "jpm-release-"));
// 前の版のインストーラーを、取り違えて公開しない。
rmSync(output, { recursive: true, force: true });
try {
  const config = path.join(folder, "pubkey.json");
  writeFileSync(config, JSON.stringify({ plugins: { updater: { pubkey } } }));
  const tauri = path.join(root, "node_modules", "@tauri-apps", "cli", "tauri.js");
  const args = [tauri, "build", "--config", "src-tauri/tauri.release.conf.json", "--config", config];
  process.exitCode = spawnSync(process.execPath, args, { cwd: root, stdio: "inherit" }).status ?? 1;
  if (process.exitCode === 0) {
    // GitHubは空白を「.」に変えて保存する。更新情報のURLと合うよう、先に変えておく。
    for (const name of readdirSync(output)) {
      renameSync(path.join(output, name), path.join(output, name.replaceAll(" ", ".")));
    }
  }
} finally {
  rmSync(folder, { recursive: true });
}
