# デスクトップアプリ基盤 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** GUIとCLIが、GUIを閉じても残る1つの常駐プロセスへ接続する土台を作る。

**Architecture:** `java-manager-core` が通信・サーバー・クライアント・自動起動を持つ。常駐プロセス `java-managerd`、CLI `java-manager`、Tauri製GUIはその薄い利用者とする。通信は名前付きパイプ上の1接続1要求のJSON行。

**Tech Stack:** Rust（stable-msvc）、tokio、windows-sys、clap、Tauri 2、React + TypeScript、Vite、Vitest

**Spec:** `docs/superpowers/specs/2026-12-28-desktop-foundation-design.md`

## Global Constraints

- 名前付きパイプは同じPCの同じユーザーだけが接続でき、リモート接続は拒否する。ネットワークのポートは開かない。
- 常駐プロセスは同時に1つだけ。GUIを閉じても残る。
- `daemon stop` とGUIの定期確認は、常駐プロセスを新しく起動しない。
- 失敗時のCLIは0以外の終了コードを返す。
- 画面の文言は「バックエンド接続済み」「未接続」「再接続」。
- #2〜#12の機能は作らない。

## Review Focus

1. 出力を取り込む親（AIエージェント等）からCLIを初めて実行した場合。常駐プロセスが出力の口を引き継がず、CLIの終了と同時に親へ制御が戻る。→ Task 3
2. GUIとCLIの同時起動。常駐プロセスは1つで、全員が同じPIDを得る。→ Task 3
3. 停止直後の再実行。古い終了処理とぶつからず、新しい常駐プロセスにつながる。→ Task 3
4. 不正なJSONや、途中で黙る接続。常駐プロセスは動き続け、他の接続に応答する。→ Task 1
5. GUI表示中に常駐プロセスが止まった場合。「未接続」になり、勝手に起動し直さない。→ Task 4

---

### Task 1: 通信とサーバー

**Files:**
- Create: `Cargo.toml`（workspace）、`.gitignore`、`crates/core/Cargo.toml`、`crates/core/src/{lib,protocol,pipe,server,client}.rs`
- Test: `crates/core/tests/roundtrip.rs`

**Interfaces（Produces）:**
- `protocol::PROTOCOL_VERSION: u32 = 1`、`Method::{Ping, Shutdown}`、`Request { protocol, method }`
- `protocol::DaemonInfo { version: String, protocol: u32, pid: u32 }`（JSONはcamelCase）
- `protocol::Response::{Ok(DaemonInfo), Error { code: String, message: String }}`
- `pipe::default_pipe_name() -> io::Result<String>`: `\\.\pipe\java-manager-<ユーザーSID>`。環境変数 `JAVA_MANAGER_PIPE` があれば優先
- `server::serve(pipe_name: &str) -> io::Result<ServeOutcome>`、`ServeOutcome::{Stopped, AlreadyRunning}`
- `client::Client::new(pipe_name)`、`ping()`、`shutdown()`。戻り値は `Result<DaemonInfo, ClientError>`
- `ClientError::{NotRunning, Timeout, ProtocolMismatch, Daemon, Io, ...}`、`code() -> &'static str`

- [ ] 失敗するテストを書く: `ping_returns_current_pid`、`second_server_reports_already_running`、`malformed_request_does_not_stop_server`、`silent_client_does_not_block_others`、`shutdown_stops_server`、`shutdown_works_across_protocol_versions`、`ping_without_server_is_not_running`、`pipe_grants_access_only_to_current_user`（DACLのACEが1件で、現在のSIDと一致）
- [ ] `cargo test -p java-manager-core` が失敗することを確認する
- [ ] 実装する。DACLは `D:P(A;;GA;;;<SID>)`、1台目は `first_pipe_instance(true)`、要求は最大64KB・5秒まで。次のパイプを作ってから現在の接続を処理する。別バージョンからの `Shutdown` は受け付け、`Ping` は `protocol_mismatch` を返す
- [ ] 同じコマンドが成功することを確認し、コミットする

### Task 2: 常駐プロセスと自動起動

**Files:**
- Create: `crates/daemon/{Cargo.toml,src/main.rs}`、`crates/core/src/launch.rs`

**Interfaces:**
- Consumes: Task 1の `serve`、`Client`
- Produces: `launch::ensure_running(client: &Client) -> Result<DaemonInfo, ClientError>`、`launch::stop(client: &Client) -> Result<Option<DaemonInfo>, ClientError>`（未起動なら `None`。パイプが消えるまで待つ）

- [ ] 実装する。`java-managerd.exe` は現在の実行ファイルと同じフォルダから探す。`CreateProcessW` を `bInheritHandles = FALSE`、作業フォルダは `%SystemRoot%` で呼び、呼び出し元の出力やフォルダを占有しない。ジョブからの離脱を試し、拒否されたら離脱なしで起動する。応答を最大10秒待つ
- [ ] `cargo build --workspace` が成功することを確認する（動作はTask 3の結合テストで確かめ、一緒にコミットする）

### Task 3: CLI

**Files:**
- Create: `crates/cli/{Cargo.toml,src/main.rs}`
- Test: `crates/cli/tests/cli.rs`

**Interfaces:**
- Consumes: Task 2の `ensure_running`、`stop`
- Produces: `java-manager ping [--json]`、`java-manager daemon stop [--json]`。`--json` の失敗は標準出力へ `{"error":{"code","message"}}`、終了コードは1（引数の誤りは2）

- [ ] 失敗するテストを書く（テストごとに別の `JAVA_MANAGER_PIPE` を使い、最後に停止する）: `first_ping_with_captured_output_returns`（20秒以内）、`concurrent_pings_share_one_daemon`（8並列でPIDが1種類）、`daemon_survives_and_keeps_pid`、`stop_then_ping_starts_new_daemon`、`stop_when_not_running_does_not_start_daemon`、`invalid_argument_exits_2`
- [ ] `cargo test -p java-manager-cli` が失敗することを確認し、実装後に成功を確認してコミットする

### Task 4: GUI

**Files:**
- Create: `apps/desktop/`（`package.json`、`vite.config.ts`、`tsconfig.json`、`index.html`、`src/{main.tsx,App.tsx,backend.ts,styles.css}`、`src-tauri/`）
- Test: `apps/desktop/src/App.test.tsx`

**Interfaces:**
- Consumes: Task 2の `ensure_running`、Task 1の `Client::ping`
- Produces: Tauriコマンド `connect_backend`（自動起動あり）、`backend_status`（自動起動なし）。どちらも成功は `DaemonInfo`、失敗は `{ code, message }`

- [ ] 失敗するテストを書く: 接続時に「バックエンド接続済み」とバージョン・PIDが出る。2秒ごとの確認が失敗すると「未接続」になり、`connect_backend` は追加で呼ばれない。「再接続」で復帰する
- [ ] `npm test` が失敗することを確認し、実装後に成功を確認する
- [ ] `npm run tauri dev` と `npm run tauri build` の前に、常駐プロセスとCLIも同じプロファイルでビルドされるようにする。インストーラーは作らない（`bundle.active: false`）
- [ ] 実際に起動し、設計書「完了の確認」の4項目を確かめてコミットする

### Task 5: README

**Files:**
- Modify: `README.md`

- [ ] 必要なツールとwingetコマンド、ビルド、起動、CLIの使い方、テスト、構成、困ったときの対処を書く
- [ ] 新しいcloneでREADMEのコマンドを順に実行し、ビルドと起動ができることを確認してコミットする
