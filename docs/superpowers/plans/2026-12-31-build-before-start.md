# 起動・再起動の前のビルド Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 登録アプリの起動・再起動の前に、設定したビルドコマンドを実行できるようにする。

**Architecture:** 常駐プロセスの `Manager` が、アプリごとの操作の鍵を持ったまま、止める・ビルド・起動を続けて行う。要求への応答はビルドが終わるまで返さず、ビルド中の停止は鍵を待たずに中止を伝える。

**Tech Stack:** 既存のものだけ

**Spec:** `docs/superpowers/specs/2026-12-31-build-before-start-design.md`

## Global Constraints

- 通信バージョンは13。
- `timeoutSeconds` は1〜3600、既定600。`command` は空と改行・ヌル文字を認めない。
- `build` を付けない起動・再起動の動作は変えない。

## Review Focus

1. 初回でjarがまだない → 登録でき、「ビルドして起動」できる（Task 1、2）
2. ビルドに失敗する → 起動せず、理由を示し、直してやり直せる（Task 1）
3. ビルド中に停止する → 子プロセスごと止まり、後から起動してこない（Task 1）
4. ビルド中にもう一度起動する → 二重に実行しない（Task 1）
5. 予定ポートの重複を無視してやり直す → ビルドも行う（Task 2）

### Task 1: 設定・ビルド・CLI・MCP

**Files:** Create `crates/core/src/apps/build.rs`。Modify `crates/core/src/{batch,client,logs,protocol,server,paths}.rs`、`crates/core/src/apps/{mod,config,settings}.rs`、`crates/cli/src/{main,mcp,text}.rs`、`crates/cli/tests/{apps,cli,mcp}.rs`、`schemas/apps.schema.json`、`scripts/check-schema.mjs`

**Interfaces:**
- `apps::LaunchOptions { allow_port_conflict: bool, build: bool }`、`Client::start(&self, &str, LaunchOptions)`、`Client::restart(&self, &str, LaunchOptions)`、`Client::build_log(&self, &str, u16)`
- `AppStatus::building_since: Option<DateTime<Utc>>`、`AppOverview::can_build: bool`

- [ ] 結合テストを書いて失敗を確認し、実装して成功を確認する

### Task 2: 画面とトレイ

**Files:** Create `apps/desktop/src/build.ts`。Modify `apps/desktop/src/{backend.ts,AppTable.tsx,Batch.tsx,SettingsDialog.tsx,LogDialog.tsx,LogPreviewPane.tsx,format.ts,styles.css,App.test.tsx}`、`apps/desktop/src-tauri/src/{main,tray}.rs`

- [ ] テスト（ビルドして起動・再起動、中止、失敗の理由、設定、最新のビルドのログ、未ビルド）を書いて失敗を確認し、実装する

### Task 3: 文書と全体の確認

**Files:** Modify `README.md`、`AGENTS.md`

- [ ] 文書を書き、`./scripts/check.ps1` と実際の画面、本物のGradleで確かめ、#35を閉じるPRを作る
