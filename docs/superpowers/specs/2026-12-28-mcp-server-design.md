# MCPサーバー 設計案

対象は Issue #10。既存の `java-manager.exe` に `java-manager mcp` サブコマンドを追加し、CLI・GUI と同じ常駐プロセス（`java-managerd.exe`）に接続するローカル専用 stdio MCP サーバーを提供する。

## トランスポートとアクセス制御

- **stdio 専用（JSON-RPC 2.0 over stdin/stdout）**: ネットワークポートを開かず、MCP クライアント（Codex・Claude Code 等）が現在ユーザー権限の子プロセスとして起動する。`stdout` は JSON-RPC 応答専用とし、ログや診断出力は一切混ぜない。
- **OS・パイプ境界による認証**: 常駐プロセスとの通信は既存の Windows 名前付きパイプ（現在ユーザーの SID のみにアクセスを許可する DACL 付き）を使う。
- **最小権限オプション**:
  - `--read-only`: 参照系ツールのみ許可し、起動・停止・再起動を `read_only_mode` で拒否する。
  - `--allow-app <app-id>` / 環境変数 `JAVA_MANAGER_MCP_ALLOW_APPS`: 許可するアプリ ID を限定し、一覧・状態・操作を許可対象のみに制限する（未指定時は全登録アプリを対象）。
- **外部起動 Java の保護**: 外部起動の Java の強制終了は MCP ツールとして公開しない。

## 提供する6ツールと安全確認

1. `list_java_processes`（`includeStopped?: boolean`, 既定 `true`）: 登録済みアプリと外部 Java の一覧（`includeStopped: false` で実行中のみ）。
2. `get_java_process_status`（`appId: string`）: 指定アプリの状態・PID・作業ディレクトリ・Git ワークツリー情報・ログパス。
3. `start_java_application`（`appId: string`, `allowPortConflict?: boolean`）: 指定アプリの起動。予定ポート競合時は `port_conflict` を返す。
4. `stop_java_application`（`appId: string`, `confirm: boolean`, `force?: boolean`）: 指定アプリの停止。**明示的な `appId` と `confirm: true` を必須**とし、未確認時は停止を実行せず `confirmation_required`（現在の状態付き）を返す。
5. `restart_java_application`（`appId: string`, `allowPortConflict?: boolean`）: 指定アプリの再起動。
6. `get_java_application_logs`（`appId: string`, `tail?: integer` 1..=1000, 既定 100）: 最新起動の `stdout` / `stderr` 末尾を取得。アプリ出力の非信頼データである旨（`untrustedOutput: true`）を明示する。

## 構造化応答とエラー

- 成功時は `isError: false`、`structuredContent: { ok: true, data: ... }`、および同じ JSON 文字列を `content[0].text` に返す。
- 業務・検証・アクセス制御エラーは `isError: true`、`structuredContent: { ok: false, error: { code, message, ... } }` を返す。
- JSON-RPC 構文不正や未知メソッド・未知ツールは標準 JSON-RPC エラー（`-32700`, `-32600`, `-32601`, `-32602`）を返す。
