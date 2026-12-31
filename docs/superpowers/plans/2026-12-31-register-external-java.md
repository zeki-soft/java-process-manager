# 画面からの名付けと、外部起動のJavaの登録 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 管理画面で、実行中のJavaに名前を付け、外部起動のJavaを登録できるようにする。

**Architecture:** `java::import` が1つのプロセスの起動コマンドを読み、伏せてから登録の項目に分ける。画面は、それを初期値にして既存の `SettingsDialog` を開く。名付けは既存の通信を使う。

**Tech Stack:** 既存のものだけ

**Spec:** `docs/superpowers/specs/2026-12-31-register-external-java-design.md`

## Global Constraints

- 伏せる前の値を、画面に渡さない。`PROTOCOL_VERSION` は変えない。

## Review Focus

1. `-jar` の後にJVMオプションがある、値を別の引数で取るオプション → jarやメインクラスを取り違えない（Task 1）
2. アプリの引数に `-cp` や `-jar` がある → アプリの引数のまま残す（Task 1）
3. PIDが使い回された → 別のプロセスを取り込まない（Task 1）
4. 伏せた値を直さずに保存 → 止めて、どれかを示す（Task 2）
5. 似たIDが登録済み → 番号を付ける。大文字小文字の違いも重複とみなす（Task 2）

### Task 1: 起動コマンドの解釈

**Files:** Create `crates/core/src/java/import.rs`。Modify `crates/core/src/java/mod.rs`

**Interfaces:**
- `java::import(pid: u32, started_at: DateTime<Utc>) -> Result<Imported, ImportError>`
- `Imported { jdk, working_directory, jar, classpath, main_class, jvm_options, args, ports, masked, removed, missing_classpath, argument_files, module }`

- [ ] 単体テストと、本物のJavaを使うテストを書いて失敗を確認し、実装する

### Task 2: 画面

**Files:** Create `apps/desktop/src/ProcessName.tsx`、`imported.ts`、`imported.test.ts`。Modify `ExternalTable.tsx`、`AppTable.tsx`、`App.tsx`、`SettingsDialog.tsx`、`backend.ts`、`styles.css`、`App.test.tsx`、`main.rs`、`README.md`

**Interfaces:**
- コマンド `set_process_name(pid, name)`、`import_process(pid, startedAt)`
- `suggestId(imported, usedIds): string`、`importNotes(imported): ImportNote[]`

- [ ] 画面のテストを書いて失敗を確認し、実装する
- [ ] 本物の外部起動のJavaを、名付けて、登録して、起動できることを確かめる
- [ ] 幅1020と640の実画面で確認し、`scripts/check.ps1` を通す
