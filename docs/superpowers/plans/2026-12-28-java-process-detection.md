# Javaプロセス検出 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `java-manager list [--json]` で、PC上のJavaプロセスを一覧にする。

**Architecture:** `crates/core/src/java/` が検出・秘密情報の伏せ字を担い、常駐プロセスが `list` 要求のたびに実行する。CLIは結果を表示するだけにする。

**Tech Stack:** sysinfo（プロセス情報）、windows-sys（モジュール、ファイルのバージョン、TCPの表）、regex、chrono

**Spec:** `docs/superpowers/specs/2026-12-28-java-process-detection-design.md`

## Global Constraints

- jps/jcmdを使わない。対象のプロセスに接続・変更しない。
- 取れない値は `null`（表は「不明」）。1つの失敗で全体を失敗させない。
- 伏せ字は常駐プロセスの中で行う。

## Review Focus

1. `-XX:-UsePerfData` 付きのJava → 一覧に出る（Task 2）
2. `--password 値` のように分かれた引数、接続URLやJSONの中の秘密情報 → 伏せる（Task 1）
3. 名前が `java.exe` の別物 → 出ない。名前が違うJava内蔵アプリ → 出る（Task 2）
4. 起動コマンドに制御文字 → 表示が崩れない（Task 2）
5. 更新前の常駐プロセスが動いている → 停止を促すエラー（Task 1の通信バージョン）

### Task 1: 検出と通信

**Files:** Create `crates/core/src/java/{mod,mask,windows}.rs`。Modify `crates/core/src/{lib,protocol,server,client}.rs`、`crates/core/tests/roundtrip.rs`

**Produces:**
- `java::JavaProcess { pid, name, executable, command, started_at, java_version, working_directory, ports, managed }`（JSONはcamelCase）
- `java::ProcessList { processes: Vec<JavaProcess>, unreadable_count: u32 }`、`java::list() -> io::Result<ProcessList>`
- `mask::mask_args(&[String]) -> Vec<String>`、`Client::list()`、`PROTOCOL_VERSION = 2`

- [ ] 伏せ字、判別（読めない場合を含む）、通信のテストを書き、失敗を確認する
- [ ] 実装して成功を確認し、コミットする

### Task 2: CLI

**Files:** Modify `crates/cli/src/main.rs`、`README.md`。Create `crates/cli/src/table.rs`、`crates/cli/tests/list.rs`

- [ ] 本物のJavaを起動する結合テストを書き、失敗を確認する: 全項目、`-XX:-UsePerfData`、終了の反映、別物の `java.exe`、内蔵アプリ（`jshell.exe`）
- [ ] 実装して成功を確認し、READMEを更新してコミットする
