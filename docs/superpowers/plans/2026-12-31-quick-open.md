# ブラウザで開く（クイックオープン） Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 管理画面から、待ち受けポートと登録したURLを既定のブラウザで開けるようにする。

**Architecture:** URLの検査は `local_url` にまとめ、起動完了の確認・登録の検証・開く直前の確認で使う。開くURLは画面が組み立て、Tauriのコマンドが検査して開く。

**Tech Stack:** 既存のものだけ

**Spec:** `docs/superpowers/specs/2026-12-31-quick-open-design.md`

## Global Constraints

- `http`・`https` の、このPCのURLだけを開く。`PROTOCOL_VERSION` は16。

## Review Focus

1. `http://localhost@example.com/` や `\`・引用符を含むURL → 拒む（Task 1）
2. ワークツリーの複製でポートが違う → パスだけのURLは、そのアプリのポートで開く（Task 2）
3. デバッガーなどのポートも待ち受けている → 予定ポートを優先する（Task 2）
4. 起動直後でまだ待ち受けていない → 押せない理由を示す（Task 2）
5. URLを押す → 行の選択は変えない（Task 2）

### Task 1: 登録と検査

**Files:** Create `crates/core/src/local_url.rs`、`crates/core/src/apps/links.rs`。Modify `readiness.rs`、`config.rs`、`apps/mod.rs`、`protocol.rs`、`schemas/apps.schema.json`、`scripts/check-schema.mjs`

**Interfaces:**
- `local_url::LocalUrl::parse(url) -> Option<LocalUrl>`、`local_url::is_openable(url) -> bool`
- `Link { name: Option<String>, url: String }`、`AppConfig.open_urls`、`AppOverview.open_urls`

- [ ] テストを書いて失敗を確認し、実装する

### Task 2: 画面

**Files:** Create `apps/desktop/src/quickOpen.ts`、`quickOpen.test.ts`、`OpenLink.tsx`、`apps/desktop/src-tauri/src/shell.rs`。Modify `AppTable.tsx`、`ExternalTable.tsx`、`SettingsDialog.tsx`、`backend.ts`、`styles.css`、`App.test.tsx`、`log_commands.rs`、`main.rs`、`README.md`

**Interfaces:**
- コマンド `open_url(url)`
- `portUrl(port, links)`、`linkUrl(link, app): string | null`

- [ ] テストを書いて失敗を確認し、実装する
- [ ] 実画面（幅1020と640）で確認し、本物のブラウザで開くことを確かめる
- [ ] `scripts/check.ps1` を通す
