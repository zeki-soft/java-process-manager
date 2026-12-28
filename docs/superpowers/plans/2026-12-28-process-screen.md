# 一覧・操作画面 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** GUIで登録したアプリとそのほかのJavaを一覧にし、操作できるようにする。

**Architecture:** 画面は `overview` を2秒ごとに読み、操作の直後にも読み直す。状態の判断は常駐プロセスに任せ、画面は表示と操作中の印だけを持つ。

**Tech Stack:** 既存のものだけ

**Spec:** `docs/superpowers/specs/2026-12-28-process-screen-design.md`

## Review Focus

1. 操作中に古い更新が届く → 表示が一瞬戻らない（Task 2）
2. 常駐プロセスが止まる → 一覧は残り、操作できず、再接続で戻る（Task 2）
3. `apps.json` 全体が壊れている → 理由を示し、動いているアプリは止められる（Task 1）
4. 停止が時間切れになった後で終了する → 古いエラーと強制終了が消える（Task 2）
5. 確認中に対象が終了する → 別のものを止めず、理由を示す（Task 2、照合は#3で実装済み）

### Task 1: `overview`

**Files:** Modify `crates/core/src/apps/{mod,config}.rs`、`protocol.rs`、`server.rs`、`client.rs`、`crates/cli/tests/apps.rs`

- [ ] 結合テストを書いて失敗を確認し、実装して成功を確認する

### Task 2: 画面

**Files:** Modify `apps/desktop/src/{App.tsx,App.test.tsx,backend.ts,styles.css}`、`apps/desktop/src-tauri/src/main.rs`、`README.md`。Create `apps/desktop/src/{AppTable,ExternalTable,format}.tsx`

- [ ] 画面のテストを書いて失敗を確認し、実装して成功を確認する
- [ ] 本物のJavaを使い、実際の画面で操作を確かめる
