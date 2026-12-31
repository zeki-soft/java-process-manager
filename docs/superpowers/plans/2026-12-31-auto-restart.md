# 異常終了時の自動再起動 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 異常終了した登録アプリを、設定に応じて間隔を延ばしながら自動で起動し直す。

**Architecture:** `Manager::refreshed` が終了を記録するときに次の予定も決め、`state.json` に残す。`serve` が1秒ごとに `Manager::supervise` を呼び、時刻が来たものを既存の `launch` で起動する。

**Tech Stack:** 既存のものだけ

**Spec:** `docs/superpowers/specs/2026-12-31-auto-restart-design.md`

## Global Constraints

- `state` の値は増やさない。自動再起動が関わらないアプリの出力は変えない。
- `maxRetries` は1〜20で既定3、`delaySeconds` は1〜300で既定2。待ち時間は2倍ずつ、上限300秒。
- 60秒動き続け、`healthCheck` があれば準備完了したら、回数を0に戻す。

## Review Focus

1. 誰も状態を問い合わせていない間に落ちる → 常駐プロセスだけで再起動する（Task 2）
2. 再起動の処理中に `stop --force` が来る → 起動したままにしない（Task 2）
3. PCの再起動後に古い予定が残っている → 起動しない（Task 2）
4. 待っている間に別のプロセスがポートを使う → 1回と数え、理由を示す（Task 2）
5. 再試行のたびにトレイ通知が出る → 上限に達したときだけ出す（Task 3）

### Task 1: 設定と予定の計算

**Files:** Create `crates/core/src/apps/restart.rs`。Modify `crates/core/src/apps/{mod,config}.rs`、`crates/core/src/process.rs`、`schemas/apps.schema.json`、`scripts/check-schema.mjs`

**Interfaces:**
- `pub struct AutoRestart { pub max_retries: u8, pub delay_seconds: u16 }`、`validate(&self) -> Result<(), String>`、`after(&self, done: u8, now: DateTime<Utc>) -> AutoRestartStatus`
- `pub struct AutoRestartStatus { attempt: u8, max_retries: u8, next_retry_at: Option<DateTime<Utc>>, exhausted: bool, last_error: Option<String> }`
- `process::logon_session() -> io::Result<u64>`

- [ ] 単体テスト（既定値と範囲、倍に延びて300秒で止まる、上限）を書き、実装する

### Task 2: 常駐プロセス

**Files:** Modify `crates/core/src/apps/{mod,state}.rs`、`crates/core/src/{server,protocol,client}.rs`（通信バージョン11）、`crates/cli/src/{text,mcp}.rs`、`crates/cli/tests/{apps,cli}.rs`

**Interfaces:** `Manager::supervise(self: &Arc<Self>)`、`AppStatus::auto_restart: Option<AutoRestartStatus>`

- [ ] 結合テストを書いて失敗を確認する: 問い合わせなしの再起動、上限、起動直後の失敗と正常終了では予定しない、`stop`・設定OFFでの取りやめ、常駐プロセスの入れ替え、別のサインインの予定、ポートの重複
- [ ] 実装して成功を確認する

### Task 3: 画面とトレイ

**Files:** Create `apps/desktop/src/autoRestart.ts`。Modify `apps/desktop/src/{backend.ts,format.ts,AppTable.tsx,SettingsDialog.tsx,styles.css,App.test.tsx,healthCheck.ts}`、`apps/desktop/src-tauri/src/tray.rs`

- [ ] テスト（待機中・上限・再起動後の表示、取りやめ、設定の保存と誤り、通知の条件）を書いて失敗を確認し、実装する

### Task 4: 文書と全体の確認

**Files:** Modify `README.md`、`AGENTS.md`

- [ ] 文書を書き、`./scripts/check.ps1` と実際の画面で確かめ、#39を閉じるPRを作る
