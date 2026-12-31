# ログの絞り込み・正規表現検索・フォルダを開く Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** ログ画面で、レベルと正規表現による絞り込みと、ログフォルダを開く操作をできるようにする。

**Architecture:** `logs::search` が行の判定（レベル、一致箇所）を受け持つ。表示中のページと、起動全体の検索の両方が同じ判定を使い、画面は `lines[]`（元の文字列と一致箇所）を受け取って色を付ける。

**Tech Stack:** 既存のものだけ（`regex` は `java-manager-core` で使用済み）

**Spec:** `docs/superpowers/specs/2026-12-31-log-investigation-design.md`

## Global Constraints

- 結果は最大1,000行、合計1MBまで。強調する一致箇所は合計5,000まで。
- 一致箇所は、色のコードを除いた文字列でのUTF-16の位置で渡す。
- 既定の設定では、今の表示と検索の結果を変えない。
- 常駐プロセスとの通信は変えない（ログは画面のプロセスが直接読む）。

## Review Focus

1. ERRORのスタックトレースがファイルの分割をまたぐ → 続きも残る（Task 1）
2. 改行のない巨大な出力 → メモリと応答の大きさに上限がある（Task 1）
3. 入力の途中で正規表現が不完全になる → ログは消えず、理由が出る（Task 1、2）
4. 日本語のログや日本語版の標準ロガー → 一致箇所がずれず、レベルを読める（Task 1）
5. 条件を続けて変える → 前の条件の遅い結果で上書きしない（Task 2）

### Task 1: 判定と検索

**Files:** Create `crates/core/src/logs/search.rs`。Modify `crates/core/src/logs.rs`

**Interfaces:**
- `logs::Filter { query, case_sensitive, regex, matches_only, min_level }`
- `logs::filtered_page(&Paths, id, run, Stream, part, end, &Filter) -> io::Result<FilteredPage>`
- `logs::search(&Paths, id, run, Stream, &Filter, known: Option<&str>) -> io::Result<Option<Found>>`
- `logs::folder(&Paths, id, run: Option<&str>) -> io::Result<PathBuf>`

- [ ] 単体テストを書いて失敗を確認し、実装する。100MBのログで時間を測る

### Task 2: 画面

**Files:** Modify `apps/desktop/src-tauri/src/{main,log_commands}.rs`、`apps/desktop/src/{backend.ts,LogView.tsx,LogDialog.tsx,LogPreviewPane.tsx,logFormat.ts,styles.css,App.test.tsx,logFormat.test.ts}`

- [ ] テストを書いて失敗を確認し、実装する

### Task 3: 文書と全体の確認

**Files:** Modify `README.md`

- [ ] 文書を書き、`./scripts/check.ps1` と実際の画面で確かめ、#38を閉じるPRを作る
