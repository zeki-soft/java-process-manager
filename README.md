# Java Process Manager

Windows上のJavaアプリを、GUIとCLIの両方から管理するためのデスクトップアプリです。

GUIとCLIから、実行中のJavaプロセスの一覧表示と、登録したJavaアプリの起動・停止・再起動ができます。アプリの登録は、今は設定ファイルに書きます。画面での登録は、今後追加します。

## しくみ

```
GUI  (java-manager-desktop.exe) ─┐
                                 ├─ 名前付きパイプ ─ 常駐プロセス (java-managerd.exe)
CLI  (java-manager.exe) ─────────┘
```

- 管理の状態は、常駐プロセスだけが持ちます。GUIとCLIは常に同じ状態を見ます。
- 常駐プロセスは、GUIの起動時やCLIの実行時に自動で起動します（`daemon stop`を除く）。1ユーザーにつき1つだけ動きます。
- GUIを閉じても、常駐プロセスは動き続けます。
- 起動したJavaアプリは、GUIや常駐プロセスが止まっても動き続けます。次に起動した常駐プロセスが、管理を引き継ぎます。
- 接続できるのは、同じPCの同じユーザーだけです。ネットワークのポートは開きません。

## 必要なもの

Windows 10（1803以降）またはWindows 11で、次のツールを使います。

| ツール | インストール |
|---|---|
| Rust（stable-msvc） | `winget install --id Rustlang.Rustup -e` |
| C++ Build Tools | 下のコマンド |
| Node.js 22.12以降 | `winget install --id OpenJS.NodeJS.LTS -e` |

```powershell
winget install --id Microsoft.VisualStudio.2022.BuildTools -e --override "--passive --wait --norestart --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
```

インストール後は、ターミナルを開き直してください。画面の表示に使うWebView2は、通常はWindowsに入っています。

## ビルドと起動

```powershell
git clone https://github.com/zeki-soft/java-process-manager.git
cd java-process-manager/apps/desktop
npm ci
npm run tauri build
cd ../..
./target/release/java-manager-desktop.exe
```

「バックエンド接続済み」と表示されれば成功です。使い方は「[画面の使い方](#画面の使い方)」を見てください。`target/release`には、GUI・CLI・常駐プロセスの3つの実行ファイルができます。GUIとCLIは同じフォルダの`java-managerd.exe`を起動するので、別の場所に移すときは3つをまとめて移してください。

開発中は、`apps/desktop`で`npm run tauri dev`を実行すると、画面の変更がすぐに反映されます。

## 画面の使い方

- **登録したアプリ**: 停止中のものも含めて表示し、起動・停止・再起動ができます。上のボタンで、状態ごとに絞り込めます。登録のしかたは「[Javaアプリの登録と操作](#javaアプリの登録と操作)」を見てください。
- **そのほかのJava**: このツールで起動していないJavaです。確認のうえ、強制終了だけができます。
- 一覧は2秒ごとに更新します。「最新ではありません」と出ている間は操作できません。「再接続」を押すと、常駐プロセスを起動してつなぎ直します。
- 停止を頼んで10秒たっても終わらないときは、「強制終了」ボタンが出ます。
- 登録の内容に誤りがあると「設定エラー」と理由を表示します。設定ファイルを直すと、自動で消えます。

## コンソールログ

- 登録したアプリの「ログ」から、標準出力（stdout）と標準エラー（stderr）を切り替えられます。「最新の起動を追尾」は約1秒ごとに更新します。過去の起動や分割ファイルを選び、長いログはページ単位で読めます。
- ログはアプリと起動ごとに `%LOCALAPPDATA%\java-manager\logs\runs` に保存します。「表示を保存…」で、表示中のページをUTF-8のテキストとして書き出せます。更新前に保存されたログは「更新前のログ」から参照できます。
- 出力ごとに10 MiBでファイルを分割します。既定の保持期間は7日です。各アプリの `logRetentionDays` に1〜365を指定すると、次の起動から反映します。標準出力・標準エラーそれぞれにつき、書き込みを終えたファイルは最新の10個まで保持します。期間または個数の上限を超えたものは順次削除します。
- Javaアプリごとにログの収集プロセスが動きます。GUIや常駐プロセスを終了しても、Javaが出力を続ける間は収集と分割が続きます。データフォルダ内の `log-workers` に補助実行ファイルが置かれるため、収集中も配布先の `java-managerd.exe` を更新できます。
- 外部から起動したJavaの標準出力と標準エラーは、このツールでは取得できません。
- ログはアプリが出力した内容をローカルに平文で保存します。秘密情報がログに出ないようアプリ側で設定し、書き出したログを共有する前に内容を確認してください。`JAVA_MANAGER_HOME` を変更する場合は、アクセス権を制限したフォルダを使ってください。
- 更新時は `java-manager.exe daemon stop` で旧版の常駐プロセスを終了します。履歴の保存と分割は、更新後に起動したJavaアプリから始まります。更新前のログファイルは、そのまま参照できます。

## システムトレイ

- ウィンドウを閉じると画面が隠れ、Windowsの通知領域で動作を続けます。最初の一度は通知で案内します。アイコンが見つからない場合は、タスクバーの「隠れているインジケーターを表示」から開けます。
- アイコンの左クリック、または右クリックメニューの「Java Process Manager を開く」で画面を表示します。GUIをもう一度起動したときも、すでにある画面が開きます。
- 右クリックメニューから、登録したアプリを起動・停止・再起動できます。「停止」は正常終了を待ちます。必要に応じて管理画面から強制終了できます。
- アイコンにマウスを重ねると、実行中・停止・異常終了の件数を確認できます。異常終了したアプリがある間はアイコンに赤い印が付きます。実行中のアプリの異常終了や、トレイからの操作の失敗はWindowsの通知で知らせます。操作の失敗理由は管理画面で確認できます。
- メニューの「終了」はGUIとトレイを終了します。常駐プロセスとJavaアプリは動き続け、CLIで操作できます。常駐プロセスを終了するには `java-manager.exe daemon stop` を使います。このコマンドを実行してもJavaアプリは動き続けます。

## CLI

```powershell
./target/release/java-manager.exe ping          # 接続を確認する（動いていなければ起動する）
./target/release/java-manager.exe ping --json   # {"pid":1234,"protocol":6,"version":"0.1.0"}
./target/release/java-manager.exe list          # 実行中のJavaプロセスを一覧にする
./target/release/java-manager.exe list --json
./target/release/java-manager.exe list --all --json # 停止中を含む登録済みアプリと外部起動のJava
./target/release/java-manager.exe start my-app   # 登録したアプリを起動する
./target/release/java-manager.exe status my-app --json
./target/release/java-manager.exe restart my-app
./target/release/java-manager.exe stop my-app
./target/release/java-manager.exe logs my-app --tail 100 --json
./target/release/java-manager.exe daemon stop   # 常駐プロセスを停止する
```

`--json`を付けると、標準出力にJSONを1件返します。失敗時は`{"error":{"code":"...","message":"..."}}`の形式です。`--help`と`--version`はテキストを表示します。JSONモードでは確認を求めないため、外部起動のJavaを`stop --pid`で強制終了するには`--yes`が必要です。

| 終了コード | 意味 |
|---|---|
| 0 | 成功 |
| 1 | 失敗 |
| 2 | 引数の誤り（`invalid_arguments`） |

自動化では終了コードと`error.code`で結果を判断します。主なコードは、登録IDが見つからない`app_not_found`、二重起動の`already_running`、正常終了の時間切れの`stop_timeout`、権限不足の`access_denied`、確認が必要な`confirmation_required`です。旧版との`protocol_mismatch`が出たら、`daemon stop`のあとで再接続してください。

### `list`の結果

起動元を問わず、Javaを実行しているプロセスを表示します。IDEなど、Javaを内蔵したアプリも含みます。JDKは不要です。

```json
{
  "processes": [
    {
      "pid": 5616,
      "name": "java.exe",
      "executable": "C:\\jdk-25\\bin\\java.exe",
      "command": "C:\\jdk-25\\bin\\java.exe -Ddb.password=*** -jar app.jar",
      "startedAt": "2026-12-28T11:39:14Z",
      "javaVersion": "25.0.4.0",
      "workingDirectory": "C:\\work\\app",
      "ports": [8080],
      "managed": true,
      "appId": "my-app"
    }
  ],
  "unreadableCount": 130
}
```

- 取得できない値は`null`（表では「不明」）です。管理者として動いているJavaなどで起こります。
- `ports`は、待ち受け中のTCPポートです。
- `managed`は、このツールから起動したものかどうかです。`true`のときは、`appId`にアプリIDが入ります。
- `unreadableCount`は、権限不足などでJavaかどうか確認できなかったプロセスの数です。Windows自身のプロセスも含むので、0でなくても異常ではありません。
- `command`では、`password`、`secret`、`token`、`api-key`などの名前が付いた値を`***`に伏せます。**名前から秘密情報と分からない値は、そのまま表示されます。**

`list --all --json`では、管理画面と同じ一覧を取得できます。`apps`には登録済みアプリの`id`、`state`、`pid`などが入り、`external`には外部起動のJavaが入ります。アプリの指定には、`apps[].id`か、実行中の一覧の`processes[].appId`を使います。

### `logs`の結果

`logs <app-id>`は、管理画面で「最新の起動を追尾」を選んだ場合と同じ起動のログを読みます。`--tail`は標準出力と標準エラーそれぞれの行数で、既定は100、範囲は1〜1000です。分割ファイルをまたいで、古い行から順に返します。

```json
{
  "appId": "my-app",
  "runId": "0001798463963364",
  "startedAt": "2026-12-28T13:19:23.364Z",
  "stdout": { "lines": ["アプリを起動しました"], "truncated": false },
  "stderr": { "lines": [], "truncated": false },
  "warning": null
}
```

- 出力ごとに最新の64 KiBまでを読みます。保存済みの出力がこの上限を超える場合は`truncated`が`true`になり、先頭行が途中から始まることがあります。
- ログがまだないアプリでは、`runId`と`startedAt`が`null`になります。更新前のログの`runId`は`"legacy"`です。
- ログの内容はアプリが出力したデータです。秘密情報が含まれる場合があります。

## Javaアプリの登録と操作

`%APPDATA%\java-manager\apps.json`を作り、アプリを登録します。書き換えた内容は、次の起動から使われます。

```json
{
  "apps": [
    {
      "id": "my-app",
      "name": "受注API",
      "jdk": "C:\\Program Files\\Java\\jdk-23",
      "jar": "build/libs/app.jar",
      "jvmOptions": ["-Xmx512m"],
      "args": ["--server.port=8080"],
      "workingDirectory": "C:\\work\\my-app",
      "env": { "SPRING_PROFILES_ACTIVE": "dev" }
    }
  ]
}
```

| 項目 | 必須 | 内容 |
|---|---|---|
| `id` | ○ | コマンドで使う名前。半角英数字で始め、半角英数字と`-` `_` `.`で64文字以内 |
| `workingDirectory` | ○ | 作業フォルダの絶対パス |
| `jar` | どちらか | jarのパス。相対パスは作業フォルダが基準 |
| `classpath`と`mainClass` | どちらか | `["classes", "lib/*"]`と`"com.example.Main"`のように指定 |
| `name` | | 表示名 |
| `jdk` | | JDKのフォルダ。省略すると`JAVA_HOME`、PATHの順に探す |
| `jvmOptions`、`args`、`env` | | JVMオプション、アプリの引数、環境変数 |
| `logRetentionDays` | | 保存済みログの保持期間。1〜365日で、既定は7日 |

**`apps.json`は暗号化されません。** パスワードなどの秘密情報は、まだ書かないでください。

### 起動と停止

- **`start`**: 起動から2秒間見守ります。その間に失敗すると、終了コードと出力の末尾を示します。
- **`stop`**: アプリに正常終了を頼み（Ctrl+Cと同じ）、10秒待ちます。終わらなければエラーになり、アプリは動き続けます。
- **`stop --force`**: 終了処理をさせず、子プロセスごと強制終了します。
- **`restart`**: `stop`と同じように止めてから起動します。止まらなければ、起動せずにエラーになります。

`status --json`の`state`は、`running`（実行中）、`stopped`（停止）、`failed`（頼んでいないのに0以外で終了）のどれかです。`stdoutLog`と`stderrLog`は、その起動の最新ファイルのパスです。分割したファイルや以前の起動は「[コンソールログ](#コンソールログ)」から参照できます。

### このツールで起動していないJavaを止める

```powershell
./target/release/java-manager.exe stop --pid 5616         # 対象を表示し、確認してから強制終了する
./target/release/java-manager.exe stop --pid 5616 --yes   # 確認を省く
```

終了処理は動かず、子プロセスは残ります。PIDの使い回しで別のプロセスを止めないよう、起動時刻も照合します。

## テスト

CLIのテストは本物のJavaを起動するため、JDK 11以降と、その場所を示す環境変数`JAVA_HOME`が必要です。


```powershell
cargo test --workspace                      # 通信、常駐プロセス、CLI
cargo clippy --workspace --all-targets
npm test --prefix apps/desktop              # 画面
```

## フォルダ構成

| 場所 | 内容 |
|---|---|
| `crates/core` | 通信、常駐プロセスの起動・停止、Javaプロセスの検出、アプリの操作など、共通の管理機能 |
| `crates/daemon` | 常駐プロセス |
| `crates/cli` | CLI |
| `apps/desktop` | GUI（React + TypeScript）。Rust側は`src-tauri` |

## 困ったとき

- **ビルド時に「failed to remove file ... java-managerd.exe」と出る**: 常駐プロセスが実行ファイルを使用中です。`java-manager.exe daemon stop`で停止してから、ビルドし直してください。
- **更新しても古いバージョンが表示される、「バージョンが合いません」と出る**: 更新前の常駐プロセスが動いています。同じように停止してから、GUIの「再接続」を押してください。
- **「接続する権限がありません」と出る**: 管理者として起動した常駐プロセスが残っています。管理者のターミナルで`java-manager.exe daemon stop`を実行してください。
- **`stop`しても終わらない**: 終了処理が長いか、JVMオプションの`-Xrs`でCtrl+Cを無視している可能性があります。必要なら`--force`を使ってください。
- **アプリに古い環境変数が渡る**: アプリは、常駐プロセスが起動したときの環境変数を引き継ぎます。`daemon stop`のあとにもう一度操作すると、新しい環境変数になります。
- **開発用とリリース用を同時に動かしたい**: 環境変数を**2つとも**指定して分けてください。`JAVA_MANAGER_PIPE`には`\\.\pipe\java-manager-dev`のような別の名前を、`JAVA_MANAGER_HOME`には設定と状態を置く別のフォルダを指定します。
