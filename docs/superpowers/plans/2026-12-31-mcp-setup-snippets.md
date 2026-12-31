# MCPの接続設定をコピーする Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 管理画面から、CodexとClaude CodeのMCP設定をコピーできるようにする。

**Architecture:** Rustのコマンドが `java-manager.exe` の場所を返し、`mcpSetup.ts` の純粋な関数が文を作る。`McpDialog.tsx` は選択とコピーだけを受け持つ。

**Tech Stack:** 既存のものだけ

**Spec:** `docs/superpowers/specs/2026-12-31-mcp-setup-snippets-design.md`

## Global Constraints

- 初期値は「参照と操作」「すべて」。
- 対象アプリを選ばずに「選んだアプリだけ」の文を出さない。

## Review Focus

1. パスに空白や `$` がある → 引用符が正しく、そのまま実行できる（Task 1）
2. アプリを1つも選んでいない → 全アプリを許可する文を出さない（Task 1、2）
3. 選んだ後に登録が消えた → 消えたアプリを文に残さない（Task 2）
4. クリップボードを使えない → 失敗を示す（Task 2）
5. 選び直した後 → 「コピーしました」を残さない（Task 2）

### Task 1: 文を作る

**Files:** Create `apps/desktop/src/mcpSetup.ts`、`mcpSetup.test.ts`

**Interfaces:**
- `mcpSnippet(client: McpClient, path: string, options: { readOnly: boolean; apps: string[] | null }): string | null`
- `type McpClient = "claude" | "claudeJson" | "codex"`。`apps` の `null` はすべて

- [ ] 単体テストを書いて失敗を確認し、実装する

### Task 2: 画面とパス

**Files:** Create `apps/desktop/src/McpDialog.tsx`、`apps/desktop/src-tauri/src/mcp_commands.rs`。Modify `App.tsx`、`backend.ts`、`styles.css`、`App.test.tsx`、`main.rs`、`README.md`

**Interfaces:**
- コマンド `mcp_server_path() -> Result<String, CommandError>`（見つからなければ `cli_not_found`）

- [ ] 画面のテストを書いて失敗を確認し、実装する
- [ ] 生成した文を、本物の `claude` と `codex` に空の設定フォルダで読ませる
- [ ] 幅1020と640の実画面で確認し、`scripts/check.ps1` を通す
