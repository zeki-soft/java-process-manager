# CPU・メモリ使用量と稼働時間の表示 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 実行中のJavaのCPU使用率・メモリ使用量・稼働時間を、管理画面・CLI・MCPで確認できるようにする。

**Architecture:** 常駐プロセスの `Manager` が `usage::Sampler` を1つ持ち、一覧と状態の要求のたびにPIDを渡して測る。前回のCPU時間を覚えておき、差から使用率を求める。「高負荷」の判定は画面側で行う。

**Tech Stack:** 既存のものだけ（`windows-sys` に `Win32_System_ProcessStatus` を足す）

**Spec:** `docs/superpowers/specs/2026-12-31-process-usage-design.md`

## Global Constraints

- 通信バージョンは14。
- CPUはPC全体を100%とし、小数1桁。読めない値は `null`。
- 測る間隔は0.5〜10秒。強調は1スレッド分の9割以上が10秒続いたとき。

## Review Focus

1. 権限が足りず読めないJava → `null`・「不明」と示し、ほかの値は出る（Task 1）
2. PIDが使い回された → 前のプロセスのCPU時間と比べない（Task 1）
3. 画面とCLIが同時に求める → 極端に短い間隔で計算せず、おかしな値を出さない（Task 1）
4. 起動直後だけ負荷が高い → 「高負荷」と出さない（Task 2）
5. 停止中のアプリ → 0や不明ではなく「-」と示す（Task 2）

### Task 1: 測定・CLI・MCP

**Files:** Create `crates/core/src/usage.rs`。Modify `crates/core/Cargo.toml`、`crates/core/src/{lib,process,protocol,server}.rs`、`crates/core/src/java/mod.rs`、`crates/core/src/apps/mod.rs`、`crates/core/src/batch.rs`、`crates/cli/src/{mcp,text}.rs`、`crates/cli/tests/{apps,cli,mcp}.rs`

**Interfaces:**
- `usage::Sampler::measure(&self, &[u32]) -> HashMap<u32, Usage>`（async）
- `JavaProcess` と `AppStatus` に `cpu_percent: Option<f64>`、`memory_bytes: Option<u64>`、`uptime_seconds: Option<u64>`
- `Overview::logical_processors: u32`

- [ ] 単体テストと、1スレッドを使い続けるJavaの結合テストを書いて失敗を確認し、実装する

### Task 2: 画面

**Files:** Create `apps/desktop/src/usage.tsx`。Modify `apps/desktop/src/{backend.ts,useOverview.ts,format.ts,App.tsx,AppTable.tsx,ExternalTable.tsx,styles.css,App.test.tsx}`

- [ ] テスト（値の表示、不明、停止中、10秒続いた高負荷、一時的な負荷）を書いて失敗を確認し、実装する

### Task 3: 文書と全体の確認

**Files:** Modify `README.md`、`AGENTS.md`

- [ ] 文書を書き、`./scripts/check.ps1` と実際の画面で確かめ、#37を閉じるPRを作る
