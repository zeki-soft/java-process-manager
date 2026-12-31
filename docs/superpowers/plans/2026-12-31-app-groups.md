# アプリのグループ化と一括操作 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 登録アプリをグループにまとめ、画面・CLI・トレイから一括で起動・停止・再起動できるようにする。

**Architecture:** `crates/core/src/batch.rs` の `Client::batch` が `overview` で対象を選び、アプリごとの既存の要求を並行して送って結果をまとめる。GUI・CLI・トレイは同じ関数を使う。

**Tech Stack:** 既存のものだけ

**Spec:** `docs/superpowers/specs/2026-12-31-app-groups-design.md`

## Global Constraints

- `group` は1〜40文字。前後の空白と制御文字は `config_invalid`。
- 一部が失敗しても続ける。1つでも失敗したら、CLIは終了コード1と `partial_failure`。
- グループを使わない場合の一覧の並びは変えない。

## Review Focus

1. 同じ予定ポートのアプリを同時に起動する → 先に登録したほうだけ起動する（Task 1）
2. 1つが起動に失敗する → 残りは起動し、理由と一緒に報告する（Task 1、2）
3. 一括停止の対象に、自動再起動を待つアプリがある → 後から起動してこない（Task 1）
4. グループ名の打ち間違い → 何もせず、今あるグループを示す（Task 1）
5. 停止中のアプリを含むグループの再起動 → 停止中のものは起動しない（Task 1）

### Task 1: 設定・一括操作・CLI

**Files:** Create `crates/core/src/batch.rs`。Modify `crates/core/src/{lib,client,protocol}.rs`（通信バージョン12）、`crates/core/src/apps/{mod,config}.rs`、`crates/cli/src/{main,text}.rs`、`crates/cli/tests/{apps,cli}.rs`、`schemas/apps.schema.json`、`scripts/check-schema.mjs`

**Interfaces:**
- `pub enum Operation { Start, Stop, Restart }`、`pub enum Target { All, Group(String) }`、`pub struct Options { allow_port_conflict, force, wait: bool }`
- `Client::batch(&self, Operation, &Target, Options) -> Result<BatchResult, ClientError>`
- `BatchResult { operation, group: Option<String>, succeeded, skipped, failed: usize, results: Vec<AppResult> }`、`BatchResult::summary(&self) -> String`
- `AppResult { id, name, outcome: Outcome, status: Option<AppStatus>, error: Option<Failure> }`
- `AppOverview::group: Option<String>`

- [ ] 結合テストを書いて失敗を確認し、実装して成功を確認する

### Task 2: 画面とトレイ

**Files:** Modify `apps/desktop/src/{backend.ts,App.tsx,AppTable.tsx,SettingsDialog.tsx,styles.css,App.test.tsx}`、`apps/desktop/src-tauri/src/{main,tray}.rs`

**Interfaces:** Tauriコマンド `batch_apps(operation, group: Option<String>) -> BatchResult`

- [ ] テスト（見出しと並び、絞り込み、一括操作と失敗の表示、全体の停止の確認、設定、トレイのメニュー）を書いて失敗を確認し、実装する

### Task 3: 文書と全体の確認

**Files:** Modify `README.md`、`AGENTS.md`

- [ ] 文書を書き、`./scripts/check.ps1` と実際の画面で確かめ、#36を閉じるPRを作る
