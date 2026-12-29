# MCP経由でのJavaプロセス任意名付け 設計案

対象は Issue #27。Spring Boot 等から外部起動された Java プロセスを含め、MCP 経由で実行中の Java プロセスに任意の名前（表示名）を付け、GUI・CLI・MCP の一覧すべてで共通に表示できるようにする。

## 常駐プロセスでの管理と永続化

- **データモデル**: `crates/core/src/apps/labels.rs`（保存先 `%LOCALAPPDATA%\java-manager\process-names.json`）で `PID -> { created: u64, name: String }` を管理する。
- **PID 再利用の防止**: Windows の 100 ナノ秒精度のプロセス起動時刻（`ProcessHandle::created()`）と紐付けて保存する。常駐プロセス起動時および `list` / `overview` のたびに、プロセスが生存中で起動時刻が一致するエントリだけを残し、終了済み・別プロセスのラベルは自動削除する。
- **対象検証**: 名前を設定する際は `ProcessHandle::open(pid)` で生存中かつ `java::is_java(pid)` であることを検証する。名前は前後の空白を除いた 1〜120 文字（制御文字不可）とし、`null` または空文字を指定すると名前を解除する。
- **既存互換性**: `JavaProcess` および `AppStatus` に任意の `displayName: Option<String>` を追加し、既存の `name`（`java.exe` 等）や登録名は維持する。

## プロトコルと MCP ツール

- **プロトコル v9**: `Method::SetProcessName { pid: u32, name: Option<String> }` を追加する。
- **MCP ツール `set_java_process_name`**:
  - 引数: `{ pid: integer (>=1), name?: string | null }`（`name` 省略・`null`・空文字で解除）。
  - 既存のアクセス制御に従い、`--read-only` では `read_only_mode`、`--allow-app` / `JAVA_MANAGER_MCP_ALLOW_APPS` 指定時は許可対象外のプロセスを `app_not_allowed` で拒否する。
  - 構造化応答（`structuredContent` + JSON テキスト）で設定後の `pid`・`displayName`・`processName`・`startedAt`・`workingDirectory`・`managed`・`appId` を返す。

## GUI・CLI 表示

- **GUI**: `ExternalTable` と確認ダイアログで `displayName` を主表示し、元の実行ファイル名（`java.exe` 等）を併記する。`AppTable` でも `displayName` が設定されている場合は優先表示する。
- **CLI**: `list` / `list --all` / `status` の JSON に `displayName` を含め、テキスト表示にも反映する。
