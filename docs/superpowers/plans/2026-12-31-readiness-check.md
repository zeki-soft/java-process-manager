# 起動完了（Ready）検知 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 登録アプリの起動完了を検知し、画面・トレイ・CLI・MCPで区別して示し、完了まで待てるようにする。

**Architecture:** 常駐プロセスが起動ごとに確認用のタスクを1つ動かし、結果を `tokio::sync::watch` で `Manager` に渡す。使う設定は `state.json` の記録に残し、常駐プロセスが入れ替わったら同じ設定で確認し直す。`--wait` はクライアントが `status` を繰り返し読む。

**Tech Stack:** 既存のものだけ（HTTPは `tokio::net::TcpStream` で最小限のGETを送る）

**Spec:** `docs/superpowers/specs/2026-12-31-readiness-check-design.md`

## Global Constraints

- `state` の値は増やさない。`readiness` は `starting` / `ready` / `timedOut` で、`healthCheck` がないか動いていなければ出力しない。
- `expectedStatus` は100〜599で既定200。`timeoutSeconds` は1〜600で既定60。確認の間隔は1秒。
- 接続先は `http://` の `localhost`、`127.0.0.1`、`[::1]` だけ。リダイレクトは追わない。
- 時間切れでもアプリは止めず、確認を続ける。`ready` のあとは確認しない。
- `healthCheck` のないアプリの動作と出力は変えない。

## Review Focus

1. 別のプロセスが同じポートで待ち受けている → `ready` にしない（Task 1、2）
2. 接続は受けるが応答しないHTTPサーバー → 設定した時間で `timedOut` になる（Task 1）
3. URLに改行や空白、`@` が混ざる → `config_invalid` にし、余分なヘッダーを送らない（Task 1）
4. `--wait` の途中でアプリが落ちる、または別の端末から止められる → すぐに理由を示して失敗する（Task 3）
5. 準備前に常駐プロセスが入れ替わる → 確認し直して `ready` になる（Task 2）

### Task 1: 設定と確認処理

**Files:** Create `crates/core/src/apps/readiness.rs`。Modify `crates/core/src/apps/{mod,config}.rs`、`crates/core/src/process.rs`、`schemas/apps.schema.json`、`scripts/check-schema.mjs`

**Interfaces:**
- `pub enum HealthCheck { Http { url: String, expected_status: u16, timeout_seconds: u16 }, Tcp { port: u16, timeout_seconds: u16 } }`（`type` で区別、未知の項目はエラー）
- `pub enum Readiness { Starting, Ready, TimedOut }`
- `HealthCheck::validate(&self) -> Result<(), String>`。`AppConfig::prepare_command` から呼ぶ
- `pub(super) fn watch(check: HealthCheck, process: Arc<ProcessHandle>) -> watch::Receiver<Readiness>`
- `ProcessHandle::tree_pids(&self) -> io::Result<Vec<u32>>`（自分と子孫）
- `AppConfig::health_check: Option<HealthCheck>`

- [ ] 単体テストを書いて失敗を確認する: 既定値と未知の項目、URLの可否（`https`、外部ホスト、`user@`、空白・改行、ポート0は不可）、503→200で `Ready`、302は不合格、応答しないサーバーは1秒で `TimedOut`、時間切れの後の200で `Ready`、他プロセスのポートでは不合格、`tree_pids` が孫を含む
- [ ] 実装して成功を確認し、コミットする

### Task 2: 常駐プロセスへの組み込み

**Files:** Modify `crates/core/src/apps/{mod,state}.rs`、`crates/core/src/protocol.rs`（`PROTOCOL_VERSION` を10へ）、`crates/cli/tests/apps.rs`

**Interfaces:**
- `AppStatus::readiness: Option<Readiness>`、`Record::Running::health_check: Option<HealthCheck>`
- `Inner::readiness: HashMap<String, watch::Receiver<Readiness>>`

- [ ] 結合テストを書いて失敗を確認する: `starting` → `ready`、時間切れの後の `ready`、常駐プロセスの入れ替え後の `ready`、他プロセスのポート、停止後は項目なし、設定の誤りは `config_invalid`
- [ ] 実装して成功を確認し、コミットする

### Task 3: `--wait` と `waitUntilReady`

**Files:** Modify `crates/core/src/client.rs`、`crates/cli/src/{main,mcp,text}.rs`、`crates/cli/tests/{apps,mcp}.rs`

**Interfaces:**
- `Client::wait_until_ready(&self, started: AppStatus) -> Result<AppStatus, ClientError>`。`start` / `restart` の戻り値を渡す
- エラーコードは `ready_timeout` と `app_start_failed`

- [ ] 結合テストを書いて失敗を確認する: 準備完了で成功、時間切れでも `running` のまま、途中の異常終了（終了コードを含む）、待機中の `stop`、`healthCheck` なしの `--wait`、MCPの `waitUntilReady`
- [ ] 実装して成功を確認し、コミットする

### Task 4: 画面とトレイ

**Files:** Modify `apps/desktop/src/{backend.ts,format.ts,AppTable.tsx,LogPreviewPane.tsx,SettingsDialog.tsx,styles.css,App.test.tsx}`、`apps/desktop/src-tauri/src/tray.rs`

- [ ] 画面のテストを書いて失敗を確認する: 3つの表示、設定の保存（`http`、`tcp`、なし）、範囲外の値は保存せずエラー
- [ ] 実装して成功を確認し、コミットする

### Task 5: 文書と全体の確認

**Files:** Modify `README.md`、`AGENTS.md`

- [ ] 設定項目、`readiness`、`--wait`、`waitUntilReady` を書く
- [ ] `./scripts/check.ps1` を通し、本物の画面で表示を確かめる
- [ ] コミットし、#34を閉じるPRを作る
