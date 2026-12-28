# Javaアプリの起動・停止 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 登録したJavaアプリを、CLIから起動・停止・再起動・状態確認できるようにする。

**Architecture:** 常駐プロセスの `apps::Manager` が、プロセスのハンドルと `state.json` を持つ。終了は問い合わせのたびにハンドルで確かめる。Ctrl+Cは、コンソールの切り替えが常駐プロセス全体に影響しないよう、`java-managerd --send-ctrl-c <PID>` という短命の補助プロセスから送る。

**Tech Stack:** 既存のものだけ（windows-sysの機能を追加）

**Spec:** `docs/superpowers/specs/2026-12-28-java-app-control-design.md`

## Global Constraints

- 頼まれていない強制終了をしない。PIDだけで対象を決めない。
- 設定・状態・出力の場所は `JAVA_MANAGER_HOME` で差し替えられる（テストは必ず使う）。
- 通信バージョンは3。

## Review Focus

1. Ctrl+Cを無視する設定は子プロセスへ引き継がれる → 常駐プロセスで解除しないと正常終了できない（Task 2）
2. 常駐プロセスを止めて再び起動 → 同じPIDを引き継ぎ、停止もできる（Task 2）
3. 同時の `start` → 1つだけ起動する（Task 2）
4. 終わらないアプリの停止 → エラーになり動き続け、`--force` で子ごと止まる（Task 2）
5. 日本語（MS932）のJavaのエラー → 文字化けせず示す（Task 1）

### Task 1: 部品

**Files:** Create `crates/core/src/{process,paths}.rs`、`crates/core/src/apps/{config,state,console,output}.rs`。Modify `launch.rs`

- [ ] 設定の検証、状態の保存、出力の末尾、プロセスのハンドルを、単体テストを先に書いて実装する

### Task 2: 管理とCLI

**Files:** Create `crates/core/src/apps/mod.rs`、`crates/cli/tests/apps.rs`。Modify `protocol.rs`、`server.rs`、`client.rs`、`java/mod.rs`、`crates/daemon/src/main.rs`、`crates/cli/src/*`、`README.md`

**Produces:** `Method::{Start,Stop,Restart,Status,StopExternal}`、`AppStatus`、`JavaProcess::app_id`

- [ ] 本物のJavaを使う結合テストを書き、失敗を確認する
- [ ] 実装して成功を確認し、READMEを更新してコミットする
