# JDKの自動検出 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 設定画面で、PCにあるJDKを候補から選べるようにする。

**Architecture:** `core::jdk` が環境変数と代表的な場所からJDKを探す。管理画面のコマンドがそれを返し、`JdkField.tsx` が候補と入力欄を示す。

**Tech Stack:** 既存のものだけ

**Spec:** `docs/superpowers/specs/2026-12-31-detect-jdks-design.md`

## Global Constraints

- Javaを起動しない。`PROTOCOL_VERSION` と `apps.json` の形式を変えない。

## Review Focus

1. 存在しない場所や、壊れた `release` → 飛ばすか「版不明」にする（Task 1）
2. `JAVA_HOME` の末尾の `\` や、リンク経由の重複 → 1つにまとまる（Task 1）
3. Java 8の `1.8.0_392` → 21より後に並ぶ（Task 1）
4. 保存済みのパスの大文字小文字や区切りが候補と違う → 同じものとして選ばれる（Task 2）
5. 検出に失敗 → 手入力と保存はできる（Task 2）

### Task 1: 検出

**Files:** Create `crates/core/src/jdk.rs`。Modify `crates/core/src/lib.rs`

**Interfaces:**
- `jdk::installed() -> Vec<Jdk>`、`Jdk { path: String, version: Option<String>, jre: bool, java_home: bool }`

- [ ] 単体テストを書いて失敗を確認し、実装する

### Task 2: 画面

**Files:** Create `apps/desktop/src/JdkField.tsx`。Modify `SettingsDialog.tsx`、`backend.ts`、`App.test.tsx`、`settings_commands.rs`、`main.rs`、`README.md`

**Interfaces:**
- コマンド `installed_jdks() -> Vec<Jdk>`

- [ ] 画面のテストを書いて失敗を確認し、実装する
- [ ] 幅1020と640の実画面で確認し、`scripts/check.ps1` を通す
