# 自動テストと GitHub Actions CI 設計案

対象は Issue #12。ローカル・PR の両方で品質と Windows ビルドを継続検証できるテスト基盤と CI ワークフローを整備する。

## テスト階層

1. **ユニットテスト（Rust）**:
   - プロセス列挙・JVM 識別・ポート紐付け・機密引数マスク（`crates/core/src/java/`）
   - プロセスツリー終了・終了コード・時刻照合（`crates/core/src/process.rs`）
   - Windows 名前付きパイプ DACL アクセス制御（`crates/core/src/pipe.rs`）
   - 設定検証・重複ID・DPAPI 復号失敗時の `secret_unavailable`（`crates/core/src/apps/config.rs`）
   - Git ワークツリー検出・残存判定（`crates/core/src/git.rs`）
   - ログのページ読み取り・保持期間整理・末尾連結（`crates/core/src/logs/`）
   - MCP プロトコル交渉・`--read-only`・`--allow-app` ポリシー（`crates/cli/src/mcp.rs`）
   - トレイメニュー ID 保持・異常終了通知・隔離レジストリ自動起動（`apps/desktop/src-tauri/`）
2. **短時間 Java プロセス結合テスト（Rust + 実 JDK）**:
   - `crates/cli/tests/apps.rs`: 起動・正常終了・強制終了・再起動・常駐プロセス引き継ぎ・即時起動失敗・遅延異常終了・二重起動（並列 `already_running`）・10 MiB 大量ログ分割と `truncated`・DPAPI 暗号化設定・Git ワークツリー分離/ポート重複/残存プロセス検出
   - `crates/cli/tests/cli.rs`: `ping`・`daemon start/status/stop`・パイプ権限不足（`access_denied`）・JSON 引数エラー
   - `crates/cli/tests/list.rs`: 外部 Java 検出・組み込み JVM 検出・終了反映
   - `crates/cli/tests/mcp.rs`: stdio MCP サーバーの6ツールと CLI 状態一致・停止確認・アクセス制御
3. **GUI テスト（Vitest + Testing Library）**:
   - `apps/desktop/src/App.test.tsx`: 一覧・絞り込み・起動/停止/強制終了・ポート重複無視起動・ログ追尾/保存・設定登録/編集/削除/複製・自動起動切替とエラー表示・切断/再接続

## GitHub Actions CI（`.github/workflows/ci.yml`）

`windows-latest` 上で PR・`main` push・手動実行に対し3ジョブを並列・段階実行する。
- `frontend`: JSON Schema 検証、GUI テスト、`tsc --noEmit && vite build`
- `rust-test`: `cargo fmt --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace`（Temurin JDK 21）
- `windows-build`: `npm run build:installer` による全バイナリと NSIS インストーラーのビルド検証とアーティファクト保存

ローカルでも `./scripts/check.ps1`（`-BuildInstaller` オプション付き）で同じ検証を実行できる。
