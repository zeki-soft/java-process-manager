# MCPのログ検索ツール Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** MCPから、最新の起動のログ全体を検索できるようにする。

**Architecture:** `logs::grep` が、`logs::search` と同じ読み込みと行の判定を使い、一致した行を前後の行と一緒にまとめる。常駐プロセスが実行し、MCPは結果に `untrustedOutput` を付けて返す。

**Tech Stack:** 既存のものだけ

**Spec:** `docs/superpowers/specs/2026-12-31-mcp-log-search-design.md`

## Global Constraints

- `contextLines` 0〜50（既定5）、`limit` 1〜200（既定20）、本文は合計32KBまで、1行1,000文字まで。
- `PROTOCOL_VERSION` を15にする。
- 画面の絞り込みの結果は変えない。

## Review Focus

1. 一致がとても多い → 新しいものだけを残し、メモリも応答も増え続けない（Task 1）
2. 1件の一致でも前後が大きい → 一致した行は残し、前後を省く（Task 1）
3. 改行のない長い行の途中に一致 → 一致箇所の周辺が見える（Task 1）
4. 片方の出力だけに一致が多い → もう片方の結果が消えない（Task 1）
5. 正規表現が誤っている → 全行を返さず、理由を返す（Task 1、2）

### Task 1: 検索（core）

**Files:** Create `crates/core/src/logs/grep.rs`。Modify `logs.rs`、`logs/search.rs`

**Interfaces:**
- `logs::LogQuery { query, regex, case_sensitive, level: Option<Level>, stream: Option<Stream>, context_lines: u16, limit: u16 }`、`LogQuery::check(&self) -> Result<(), String>`
- `logs::grep(&Paths, id, &LogQuery) -> io::Result<LogMatches>`

- [ ] 単体テストを書いて失敗を確認し、実装する

### Task 2: 通信とMCPツール

**Files:** Modify `protocol.rs`、`client.rs`、`server.rs`、`apps/mod.rs`、`crates/cli/src/mcp.rs`、`crates/cli/tests/mcp.rs`、`README.md`

**Interfaces:**
- `Method::SearchLogs { id, query: LogQuery }`、`Client::search_logs(&str, LogQuery) -> Result<LogMatches, ClientError>`

- [ ] 結合テスト（一致、前後の行、`--read-only`、`--allow-app`、正規表現の誤り）を書いて失敗を確認し、実装する
- [ ] READMEを直し、`scripts/check.ps1` を通す
