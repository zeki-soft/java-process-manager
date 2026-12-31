# Java Process Manager

Windows上のJavaアプリを、GUIとCLIの両方から管理するためのデスクトップアプリです。

GUIとCLIから、実行中のJavaプロセスの一覧表示と、登録したJavaアプリの起動・停止・再起動ができます。管理画面からアプリの登録と設定の変更ができます。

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
- 接続できるのは、同じPCの同じユーザーだけです。ネットワークのポートは開きません。画面やCLIも、接続先が同じユーザーの常駐プロセスだと確かめてから要求を送ります。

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

## 配布とインストール（Windowsインストーラー）

Windows用のNSISインストーラー（`setup.exe`）をビルドするには、`apps/desktop`で次を実行します。

```powershell
cd apps/desktop
npm ci
npm run build:installer
```

`target/release/bundle/nsis/Java Process Manager_<version>_x64-setup.exe` が生成されます。

- **インストール方式**: 管理者権限が不要なユーザー単位インストール（既定: `%LOCALAPPDATA%\Java Process Manager`）です。`java-manager-desktop.exe` と同じフォルダに `java-managerd.exe` と `java-manager.exe` が同梱されます。
- **更新時の動作**: インストール開始前に既存の `java-manager.exe daemon stop` を自動実行して常駐プロセスを停止します。起動中のJavaアプリは動き続けます。停止できないときは確認を表示し、アプリ内の更新とサイレント実行（`/S`）では中断します。CodexなどがMCPサーバーを使っている間も更新できますが、新しい版を使うには、更新後にそのセッションを開き直してください。
- **アンインストールと設定保存方針**: Windowsの「アプリと機能」またはインストール先の `uninstall.exe` からアンインストールできます。アンインストール時は常駐プロセスを停止し、ログオン時の自動起動登録も自動で解除します。登録設定（`%APPDATA%\java-manager`）とログ・状態（`%LOCALAPPDATA%\java-manager`）は、再インストールや更新時にDPAPI保護済みの設定を引き継げるよう**残します**。MCPサーバーが動いていると `java-manager.exe` が残るので、先にCodexなどのセッションを終えてください。設定やログも含めて完全に削除したい場合は、アンインストール後にこれら2つのフォルダを削除してください。

### Windows Defender 等の配布上の注意点

- **SmartScreen の警告**: コード署名のない実行ファイルやインストーラーを別PCで初めて実行すると、Windows Defender SmartScreen の警告（「Windows によって PC が保護されました」）が表示される場合があります。広く配布する場合は、EVコード署名証明書や Azure Trusted Signing 等で `java-manager-desktop.exe`、`java-managerd.exe`、`java-manager.exe` およびインストーラーへ署名してください（Tauriの `bundle.windows.signCommand` を利用できます）。
- **バックグラウンドプロセスと誤検知**: このツールは常駐プロセス（`java-managerd.exe`）とログ収集用の補助実行ファイル（`%LOCALAPPDATA%\java-manager\log-workers\`）をバックグラウンドで起動します。社内配布等でウイルス対策ソフトが遮断する場合は、配布元のハッシュ検証・コード署名を行ったうえで運用ポリシーに従って許可を検討してください。

### アプリ内自動アップデートと GitHub Releases 配信

公式リリース版には Tauri アップデーター（`tauri-plugin-updater`）の署名検証用公開鍵が埋め込まれており、起動時の自動確認およびトップバーの「更新を確認」から GitHub Releases の `latest.json` を参照してアプリ内でアップデートできます。更新適用時は署名検証の完了後に常駐プロセス（`java-managerd.exe`）を安全停止するため、**起動中の Java アプリは動かし続けたまま**更新できます。

自動リリース（[`.github/workflows/release.yml`](.github/workflows/release.yml)）を使うための初回セットアップ手順:

1. ローカルで署名鍵ペアを生成します（秘密鍵はリポジトリにコミットしないでください）。
   ```powershell
   cd apps/desktop
   npx tauri signer generate -w $HOME/.tauri/java-process-manager.key
   ```
2. GitHub リポジトリの **Settings → Secrets and variables → Actions** に以下を登録します。
   - **Secrets**: `TAURI_SIGNING_PRIVATE_KEY`（生成した `.key` ファイルの内容）および必要に応じて `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`
   - **Variables**: `TAURI_UPDATER_PUBKEY`（生成した `.key.pub` ファイルの内容）
3. `Cargo.toml` と `apps/desktop/package.json` のバージョンを同じ値に更新し、それと同じ番号のタグを push すると、署名付き NSIS インストーラー・`.sig`・`latest.json` が GitHub Releases へ自動公開されます。番号が違うと、公開せずに止まります。
   ```powershell
   git tag v0.2.0
   git push origin v0.2.0
   ```

公開に失敗したときは、ワークフローを手動で実行し、同じタグを入力するとやり直せます。そのタグのソースからビルドします。

※ 公開鍵を埋め込まずにローカルビルドした場合は、安全のためアプリ内アップデートは無効として案内表示されます。

## 画面の使い方

- **登録したアプリ**: 停止中のものも含めて表示し、起動・停止・再起動ができます。上のボタンで、状態ごとに絞り込めます。[グループ](#グループと一括操作)を設定すると、まとめて表示・操作できます。登録のしかたは「[Javaアプリの登録と操作](#javaアプリの登録と操作)」を見てください。
- **そのほかのJava**: このツールで起動していないJavaです。確認のうえ、強制終了できます。「登録…」を押すと、管理対象に加えられます（「[外部起動のJavaを登録する](#外部起動のjavaを登録する)」）。
- 実行中のJavaの名前の横の「✎」で、見分けやすい名前を付けられます。この名前は、プロセスが終わると消えます。登録したアプリの名前をずっと変えるには、設定の「表示名」を使ってください。
- 待ち受け中のポートを押すと、`http://127.0.0.1:<ポート>/`を既定のブラウザで開きます。よく使うページは登録できます（「[ブラウザで開く](#ブラウザで開く)」）。
- 「CPU / メモリ」と、起動時刻の下の稼働時間で、重いJavaを探せます。見方は「[CPU・メモリ使用量](#cpuメモリ使用量)」を見てください。
- 一覧は2秒ごとに更新します。「最新ではありません」と出ている間は操作できません。「再接続」を押すと、常駐プロセスを起動してつなぎ直します。
- [ビルド](#ビルドしてから起動する)を設定したアプリには、「ビルドして起動」「ビルドして再起動」が出ます。
- 停止を頼んで10秒たっても終わらないときは、「強制終了」ボタンが出ます。
- 登録の内容に誤りがあると「設定エラー」と理由を表示します。設定ファイルを直すと、自動で消えます。

### ブラウザで開く

設定の「ブラウザで開くURL」に登録したページは、アプリの実行中に、一覧の行から開けます。`apps.json`では次のように書きます。

```json
"openUrls": [
  { "name": "Swagger UI", "url": "/swagger-ui.html" },
  { "url": "https://localhost:8443/admin" }
]
```

- **`/`で始まるパス**: アプリが待ち受け中のポートで開きます。予定ポートを優先し、なければ一番小さい番号を使います。ポートだけが違う別ワークツリーのアプリにも、そのまま使えます。
- **`http://`か`https://`で始まるURL**: 書いたとおりに開きます。使えるのは、このPC（`localhost`、`127.0.0.1`、`[::1]`）のURLだけです。
- 登録したURLと同じポートを押したときは、そのURLを開きます。HTTPSのアプリでは、`https://`で始まるURLを登録してください。
- 日本語や空白は、`%E3%81%82`のような形にしてください。名前は40文字まで、URLは2,000文字までです。
- デバッガーやデータベースなど、HTTPではないポートを押すと、ブラウザにエラーが出ます。

### 外部起動のJavaを登録する

IDEやターミナルから起動したJavaの「登録…」を押すと、JDK、jarかクラスパスとメインクラス、引数、作業フォルダ、待ち受け中のポートを入れた「アプリを追加」が開きます。内容を確かめて保存すると登録されます。

- 秘密らしい値は`***`に伏せて読み取ります。`***`が残っている間は保存できません。本来の値に直すか、引数を消して「機密値」の環境変数に移してください。**名前から秘密情報と分からない値は伏せられず、保存すると`apps.json`にそのまま残ります。**
- 環境変数は取り込めません。必要なものは入力してください。
- デバッガーの接続など、IDEのための引数は除きます。実在しないクラスパスも、登録では誤りになるので除きます。除いたものは画面に表示します。
- 引数ファイル（`@ファイル`）の中身と、モジュールでの起動（`-m`）は取り込めません。残りの項目だけを入れるので、足りないものを入力してください。
- 登録しても、元のJavaは動いたままです。ポートの重複を避けるため、登録したアプリを起動する前に止めてください。
- 登録できるのは、`java.exe`か`javaw.exe`で起動したものだけです。

### CPU・メモリ使用量

- CPU使用率は、PC全体を100%とした値です。8スレッドのPCで1スレッドを使い切ると、約12%になります。計算のしかたが違うため、タスクマネージャーの値と少しずれることがあります。
- 1スレッド分以上のCPUを使う状態が10秒続くと、「高負荷」と表示します。起動直後などの一時的な負荷では表示しません。
- メモリは、使っている物理メモリ（ワーキングセット）です。ヒープの空き具合は分からないため、この値だけではメモリリークかどうかを判断できません。
- どちらもJava本体だけの値で、子プロセスの分は含みません。権限不足などで読めない値は「不明」と表示します。
- ウィンドウの幅が狭いときは、PIDの列を省きます。

## コンソールログ

- 画面右上の「ログプレビュー」を開くと、管理画面の下部ドックで選択中アプリの最新ログ（`stdout` / `stderr`）をリアルタイムにプレビューできます。一覧の行をクリックするかドック内の選択欄で対象アプリを切り替えられ、上端の境界をドラッグして高さを調整できます。自動追尾・行折り返しのON/OFFや、「詳細ログ…」から履歴・書き出し画面への移行も可能です。
- プレビュー画面および詳細ログ画面では、Spring Boot 等が出力する ANSI カラーコードの色付き表示と、プレーンログのログレベル（`ERROR` / `WARN` / `INFO` / `DEBUG`）の色分けに対応しています。検索ボックスからキーワード検索（ハイライト・件数表示・前後ジャンプ・一致行のみの絞り込み）も行えます。`Aa` で大文字と小文字を区別し、`.*` で正規表現として探します。
- 「WARN以上」「ERROR」を選ぶと、そのレベルの行だけを表示します。スタックトレースなどレベルのない行は、直前の行と同じレベルとして扱います。Java標準のロガーが出す「重大」「警告」「情報」なども判別します。
- 詳細ログ画面でレベルか「一致行のみ」を使って絞り込むと、選んだ起動の、選んだ出力のログ全体（分割したファイルも含む）から探します。表示するのは新しいほうから最大1,000行（合計1MBまで）で、条件に合う行の総数も示します。512KBを超える行は分けて調べるので、境目をまたぐ言葉は見つからないことがあります。プレビューと、絞り込まないときの検索は、表示中の範囲（1ページ64KB）だけが対象です。
- 「フォルダを開く」で、その起動のログのフォルダをエクスプローラーで開けます。
- 登録したアプリの「ログ」（またはプレビュー内の「詳細ログ…」）から、標準出力（stdout）と標準エラー（stderr）の切り替え、過去の起動や分割ファイルの選択、ページ単位の閲覧ができます。
- ログはアプリと起動ごとに `%LOCALAPPDATA%\java-manager\logs\runs` に保存します。「表示を保存…」で、表示中の行をUTF-8のテキストとして書き出せます。更新前に保存されたログは「更新前のログ」から参照できます。
- 出力ごとに10 MiBでファイルを分割します。既定の保持期間は7日です。各アプリの `logRetentionDays` に1〜365を指定すると、次の起動から反映します。標準出力・標準エラーそれぞれにつき、書き込みを終えたファイルは最新の10個まで保持します。期間または個数の上限を超えたものは順次削除します。
- Javaアプリごとにログの収集プロセスが動きます。GUIや常駐プロセスを終了しても、Javaが出力を続ける間は収集と分割が続きます。データフォルダ内の `log-workers` に補助実行ファイルが置かれるため、収集中も配布先の `java-managerd.exe` を更新できます。
- 外部から起動したJavaの標準出力と標準エラーは、このツールでは取得できません。
- ログはアプリが出力した内容をローカルに平文で保存します。秘密情報がログに出ないようアプリ側で設定し、書き出したログを共有する前に内容を確認してください。`JAVA_MANAGER_HOME` を変更する場合は、アクセス権を制限したフォルダを使ってください。
- 更新時は `java-manager.exe daemon stop` で旧版の常駐プロセスを終了します。履歴の保存と分割は、更新後に起動したJavaアプリから始まります。更新前のログファイルは、そのまま参照できます。

## システムトレイ

- ウィンドウを閉じると画面が隠れ、Windowsの通知領域で動作を続けます。最初の一度は通知で案内します。アイコンが見つからない場合は、タスクバーの「隠れているインジケーターを表示」から開けます。
- アイコンの左クリック、または右クリックメニューの「Java Process Manager を開く」で画面を表示します。GUIをもう一度起動したときも、すでにある画面が開きます。
- 右クリックメニューから、登録したアプリを起動・停止・再起動できます。「停止」は正常終了を待ちます。必要に応じて管理画面から強制終了できます。「一括操作」では、すべてのアプリまたは[グループ](#グループと一括操作)ごとに操作できます。
- アイコンにマウスを重ねると、実行中・停止・異常終了の件数を確認できます。異常終了したアプリがある間はアイコンに赤い印が付きます。実行中のアプリの異常終了や、トレイからの操作の失敗はWindowsの通知で知らせます。[自動再起動](#異常終了したときの自動再起動)を設定したアプリは、上限まで失敗したときだけ知らせます。操作の失敗理由は管理画面で確認できます。
- メニューの「終了」はGUIとトレイを終了します。常駐プロセスとJavaアプリは動き続け、CLIで操作できます。常駐プロセスを終了するには `java-manager.exe daemon stop` を使います。このコマンドを実行してもJavaアプリは動き続けます。
- **ログオン時の自動起動**: 管理画面ヘッダーまたはトレイメニューの「Windowsログオン時に自動起動」でON/OFFを切り替えられます。ONにすると `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` に `--minimized` 付きで登録され、Windowsログオン時にウィンドウを開かず通知領域に常駐します。トレイアイコンからいつでも管理画面を開けます。

## CLI

```powershell
./target/release/java-manager.exe ping          # 接続を確認する（動いていなければ起動する）
./target/release/java-manager.exe ping --json   # {"pid":1234,"protocol":17,"version":"0.1.0"}
./target/release/java-manager.exe list          # 実行中のJavaプロセスを一覧にする
./target/release/java-manager.exe list --json
./target/release/java-manager.exe list --all --json # 停止中を含む登録済みアプリと外部起動のJava
./target/release/java-manager.exe start my-app   # 登録したアプリを起動する（重複ポートを無視する場合は --allow-port-conflict）
./target/release/java-manager.exe status my-app --json
./target/release/java-manager.exe restart my-app
./target/release/java-manager.exe stop my-app
./target/release/java-manager.exe start --group backend # グループのアプリをまとめて起動する（stop・restartも同じ）
./target/release/java-manager.exe stop --all     # 動いているアプリをすべて停止する
./target/release/java-manager.exe restart my-app --build # 止めて、ビルドしてから起動する（startも同じ）
./target/release/java-manager.exe logs my-app --tail 100 --json
./target/release/java-manager.exe logs my-app --build   # 最新のビルドの出力を読む
./target/release/java-manager.exe daemon start  # 常駐プロセスを起動する
./target/release/java-manager.exe daemon status # 常駐プロセスが動いているか確認する（起動しない）
./target/release/java-manager.exe daemon stop   # 常駐プロセスを停止する（起動したアプリは動き続ける）
```

`--json`を付けると、標準出力にJSONを1件返します。失敗時は`{"error":{"code":"...","message":"..."}}`の形式です。`--help`と`--version`はテキストを表示します。JSONモードでは確認を求めないため、外部起動のJavaを`stop --pid`で強制終了するには`--yes`が必要です。

| 終了コード | 意味 |
|---|---|
| 0 | 成功 |
| 1 | 失敗 |
| 2 | 引数の誤り（`invalid_arguments`） |

自動化では終了コードと`error.code`で結果を判断します。主なコードは、登録IDが見つからない`app_not_found`、二重起動の`already_running`、起動前のポート重複の`port_conflict`、正常終了の時間切れの`stop_timeout`、権限不足の`access_denied`、接続先が同じユーザーの常駐プロセスだと確かめられない`untrusted_daemon`、確認が必要な`confirmation_required`、[一括操作](#グループと一括操作)の一部が失敗した`partial_failure`、[ビルド](#ビルドしてから起動する)に失敗した`build_failed`です。旧版との`protocol_mismatch`が出たら、`daemon stop`のあとで再接続してください。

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
      "uptimeSeconds": 7500,
      "cpuPercent": 12.5,
      "memoryBytes": 780140544,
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
- `cpuPercent`は[PC全体を100%としたCPU使用率](#cpuメモリ使用量)、`memoryBytes`は使っている物理メモリ、`uptimeSeconds`は起動からの秒数です。`list --all`と`status`にも入ります。停止中のアプリでは`null`です。起動・停止・再起動の結果ではCPUとメモリを測らないため、この2つは`null`になります。
- CPU使用率は、前回の問い合わせとの差（10秒以内）で計算します。前回がなければ、測るために約0.5秒長くかかります。
- `ports`は、待ち受け中のTCPポートです。
- `managed`は、このツールから起動したものかどうかです。`true`のときは、`appId`にアプリIDが入ります。
- `unreadableCount`は、権限不足などでJavaかどうか確認できなかったプロセスの数です。Windows自身のプロセスも含むので、0でなくても異常ではありません。
- `command`では、`password`、`secret`、`token`、`api-key`などの名前が付いた値を`***`に伏せます。**名前から秘密情報と分からない値は、そのまま表示されます。**

`list --all --json`では、管理画面と同じ一覧を取得できます。`apps`には登録済みアプリの`id`、`state`、`pid`などが入り、`external`には外部起動のJavaが入ります。`logicalProcessors`はPCのスレッド数で、`100 / logicalProcessors`が1スレッド分のCPU使用率です。アプリの指定には、`apps[].id`か、実行中の一覧の`processes[].appId`を使います。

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

## MCPサーバー

`java-manager.exe mcp` を実行すると、Codex や Claude Code などの MCP クライアントから呼び出せるローカル専用の stdio MCP サーバー（JSON-RPC 2.0）として動作します。CLI・GUI と同じ常駐プロセス（`java-managerd.exe`）に接続するため、状態は常に一致します。

### ローカルアクセス制御と安全設計

- **ネットワークポートを開きません**: stdio（標準入力・標準出力）経由でのみ通信し、クライアントが現在ユーザーの権限で起動します。常駐プロセスとの接続も現在ユーザーの SID に限定された Windows 名前付きパイプを使います。
- **停止操作の安全確認**: `stop_java_application` は明示的な `appId` と `confirm: true` を必須とします。未確認の場合は停止せず `confirmation_required`（現在の状態付き）を返します。
- **外部起動 Java の保護**: 外部起動の Java の強制終了は MCP ツールとして公開しません。登録済みのアプリ ID だけが操作対象です。
- **最小権限オプション**:
  - `--read-only`: 参照系ツールのみ許可し、起動・停止・再起動を `read_only_mode` で拒否します。
  - `--allow-app <app-id>`（複数指定可）または環境変数 `JAVA_MANAGER_MCP_ALLOW_APPS`（カンマ区切り）: 許可するアプリ ID を限定します。ほかのアプリの ID や PID は、警告やエラーの文にも出しません。環境変数を設定したのに ID が1つもないときは、起動せずに終了コード `2` で終わります。

### 提供するツール

| ツール名 | 主な引数 | 内容 |
|---|---|---|
| `list_java_processes` | `includeStopped`（既定 `true`） | 登録済みアプリと外部 Java の一覧（`false` で実行中のみ） |
| `get_java_process_status` | `appId` | 指定アプリの状態・PID・CPU・メモリ使用量・稼働時間・作業フォルダ・Git 情報・ログパス |
| `start_java_application` | `appId`, `allowPortConflict`, `waitUntilReady`, `build` | 指定アプリの起動（ポート重複時は `port_conflict`）。`waitUntilReady: true` で[起動完了](#起動完了の確認)まで待つ。`build: true` で[ビルドしてから起動](#ビルドしてから起動する)する |
| `stop_java_application` | `appId`, `confirm`（必須 `true`）, `force` | 指定アプリの停止（通常は正常終了、`force: true` で強制終了） |
| `restart_java_application` | `appId`, `allowPortConflict`, `waitUntilReady`, `build` | 指定アプリの再起動 |
| `get_java_application_logs` | `appId`, `tail`（1〜1000、既定 100） | 最新起動の `stdout` / `stderr` 末尾（`untrustedOutput: true` 付き） |
| `search_java_application_logs` | `appId`, `query`, `regex`, `caseSensitive`, `level`, `stream`, `contextLines`, `limit` | 最新起動のログ全体からの[検索](#ログの検索)（`untrustedOutput: true` 付き） |
| `set_java_process_name` | `pid`, `name`（1〜120文字、`null`/空文字で解除） | 実行中の Java プロセス（外部起動を含む）に任意の表示名を設定・変更・解除 |

`set_java_process_name` で設定した名前は常駐プロセス側でプロセスの起動時刻と紐付けて管理され、GUI・CLI（`list` / `list --all`）・MCP（`list_java_processes`）のすべてに `displayName` として反映されます。プロセス終了や PID 再利用時は自動で整理されます。`--read-only` モードでは拒否され、`--allow-app` 指定時は許可対象アプリ以外の PID への設定を拒否します。

```json
// 例: Spring Boot 等で外部起動した PID 5616 に任意の名前を付ける
{ "pid": 5616, "name": "受注API (Spring Boot)" }

// 名前を解除する場合
{ "pid": 5616, "name": null }
```

すべてのツールは `structuredContent` と `content[0].text` に同じ構造化 JSON を返します。成功時は `{"ok": true, "data": ...}`、失敗時は `isError: true` で `{"ok": false, "error": {"code": "...", "message": "..."}}` を返します（主なコード: `confirmation_required`、`read_only_mode`、`app_not_allowed`、`port_conflict`、`app_not_found`、`invalid_arguments`、`ready_timeout`）。

`waitUntilReady` で待つ間は、同じ接続のほかの呼び出しも待ちます。クライアント側のツールの制限時間が `timeoutSeconds` より短い場合は、指定せずに起動し、`get_java_process_status` の `readiness` を確認してください。

`build: true` で実行するのは、登録済みのビルドコマンドだけです。コマンドはMCPから指定も変更もできません。ビルドが終わるまで応答を返さないため、同じ接続のほかの呼び出しも待ちます。クライアントが先に時間切れになっても、ビルドと起動は続きます。進み具合は `get_java_process_status` の `buildingSince` で確認できます。

### ログの検索

`search_java_application_logs` は、最新の起動のログ全体（分割したファイルも含む）から探します。出力の多いアプリでも、読み取る量を抑えてエラーの箇所を見つけられます。

```json
// 例: ERRORを新しいほうから20件まで、前後5行と一緒に探す
{ "appId": "order-api", "level": "ERROR" }

// 例: スタックトレースの中の原因を探す
{ "appId": "order-api", "query": "Caused by", "level": "ERROR", "contextLines": 0 }
```

- `query`（`regex: true` で正規表現、`caseSensitive: true` で大文字と小文字を区別）と `level`（`ERROR` / `WARN` / `INFO` / `DEBUG`。そのレベル以上）のどちらかが必須です。両方を指定すると、両方を満たす行を探します。
- `level` だけで探すと、レベルが書かれた行だけを一致として数えます。続くスタックトレースは、`contextLines`（前後の行数。0〜50、既定5）の分だけ付きます。
- `stream` は `stdout` / `stderr` / `both`（既定）です。`limit`（1〜200、既定20）は出力ごとの一致行の上限で、新しいものを優先します。
- 結果は出力ごとに `matchedLines`（一致した行の総数）、`truncated`（省いた行があるか）、`blocks` で返します。`blocks` は連続する行のまとまりで、`startLine`（最初の行番号）、`matchLines`（一致した行の番号）、`lines`（本文）が入ります。行番号は、残っている最も古い行を1とします。
- 本文は合計32KBまで、1行は1,000文字までです。長い行は一致箇所の周辺だけを返します。色のコードは除きます。

### 接続設定をコピーする

管理画面の「MCP接続…」で、実際の `java-manager.exe` のパスが入った設定をコピーできます。Claude Code（コマンドか `.mcp.json`）、Codex（`config.toml`）、Antigravity（コマンドか `mcp_config.json`）に対応しています。「参照だけ」にすると `--read-only`、「選んだアプリだけ」にすると `--allow-app` が付きます。管理画面を別のフォルダへ移したら、設定を入れ直してください。

MCPクライアントが一部の環境変数しか渡さなくても、常駐プロセスは、Windowsに登録されたシステムとユーザーの環境変数（`JAVA_HOME`など）を補って起動します。常駐プロセスが動いている間に環境変数を変えたときは、`java-manager.exe daemon stop`で止めてください。次に使うときに、新しい値で起動します。

MCPから起動したアプリは、クライアントのセッションが終わっても動き続けます。不要になったら、MCPの `stop_java_application`、管理画面、CLIのどれかで止めてください。エクスプローラーが動いていない環境では、セッションの終了と同時に止まることがあります。避けるには、先にターミナルで `java-manager.exe daemon start` を実行してください。

手で書く場合は、次の例を参考にしてください。

### Codex の接続設定例

`%USERPROFILE%\.codex\config.toml` に追加します。`java-manager.exe` と同じフォルダに `java-managerd.exe` を置いてください。

```toml
[mcp_servers.java-process-manager]
command = "C:\\path\\to\\java-manager.exe"
args = ["mcp"]
# 参照専用にする場合: args = ["mcp", "--read-only"]
# 許可するアプリを限定する場合:
# [mcp_servers.java-process-manager.env]
# JAVA_MANAGER_MCP_ALLOW_APPS = "my-app,worker-app"
```

### Claude Code の接続設定例

コマンドで追加する場合:

```powershell
claude mcp add --scope user java-process-manager -- "C:\path\to\java-manager.exe" mcp
```

`--scope user` を付けないと、実行したフォルダだけの設定になります。パスに空白が入る場合があるので、引用符で囲んでください。

プロジェクトの `.mcp.json` に書く場合:

```json
{
  "mcpServers": {
    "java-process-manager": {
      "command": "C:\\path\\to\\java-manager.exe",
      "args": ["mcp"]
    }
  }
}
```

### Antigravity の接続設定例

Antigravity CLIのコマンドで追加する場合:

```powershell
agy mcp add java-process-manager -- "C:\path\to\java-manager.exe" mcp
```

コマンドは `%USERPROFILE%\.gemini\config\mcp_config.json` に書き込みます。Antigravity IDEも同じファイルを読みます。手で書く場合:

```json
{
  "mcpServers": {
    "java-process-manager": {
      "command": "C:\\path\\to\\java-manager.exe",
      "args": ["mcp"]
    }
  }
}
```

## Javaアプリの登録と操作

管理画面の「アプリを追加」で、アプリIDと起動設定を入力します。登録済みアプリの「設定」から編集や削除、「別ワークツリー用に複製」ができます。表示名が同じアプリも、異なるIDで登録できます。設定変更は次の起動から使われます。実行中の登録を削除した場合も、アプリは動き続け、画面から停止できます。

Gitリポジトリ内の作業フォルダを指定すると、リポジトリ名・ワークツリーパス・ブランチを自動で検出し、一覧やCLIに表示します。同じリポジトリの複数ワークツリーを別々のアプリID・ポートで登録して独立に起動・停止できます。Gitを使っていないフォルダのアプリもそのまま動作します。稼働中のアプリのワークツリーが削除された場合は「削除済みワークツリー」の残存プロセスとして警告を表示し、そのまま停止できます。

JDKは、PCで見つかったものから選べます。`JAVA_HOME`、`PATH`、`Program Files` などにある主なJDK（Oracle、Eclipse Adoptium、Microsoft、Amazon Corretto、Zulu、BellSoft、Semeru、Red Hat）と、IntelliJ・Gradle・Scoopが入れたものを探します。一覧にないときは、フォルダを直接指定してください。フォルダ名に細かい版が入るJDKは、更新するとフォルダが変わり、選び直しが必要になることがあります。

「引数・環境変数・ポート」で、使用を予定しているTCPポートを登録できます。保存前および一覧で他の登録や実際の待ち受けとの重複を表示します。起動時（`start` / `restart`）に他プロセスが予定ポートを使用中の場合は `port_conflict` で起動を止め、管理画面の「警告を無視して起動」やCLIの `--allow-port-conflict` で続行できます。

設定の保存先は `%APPDATA%\java-manager\apps.json` です。手編集には [JSON Schema](schemas/apps.schema.json) を使えます。編集中に他の変更が保存された場合は、画面から設定を読み直してください。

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
| `group` | | まとめて表示・操作するためのグループ。1〜40文字で、大文字と小文字を区別する。「[グループと一括操作](#グループと一括操作)」を参照 |
| `jdk` | | JDKのフォルダ。省略すると`JAVA_HOME`、PATHの順に探す |
| `jvmOptions`、`args`、`env` | | JVMオプション、アプリの引数、環境変数 |
| `logRetentionDays` | | 保存済みログの保持期間。1〜365日で、既定は7日 |
| `ports` | | 使用予定のTCPポート番号の配列。1〜65535で、保存時・一覧・起動前の重複確認に使う |
| `git` | | 関連付けるGit情報（`repository`・`worktreePath`・`branch`）。省略時は作業フォルダから自動検出する |
| `healthCheck` | | 起動完了の確かめ方。「[起動完了の確認](#起動完了の確認)」を参照 |
| `autoRestart` | | 異常終了したときの自動再起動。「[異常終了したときの自動再起動](#異常終了したときの自動再起動)」を参照 |
| `build` | | 起動の前に行うビルド。「[ビルドしてから起動する](#ビルドしてから起動する)」を参照 |
| `openUrls` | | 管理画面からブラウザで開くURL。「[ブラウザで開く](#ブラウザで開く)」を参照 |
| `secretEnv` | | 機密環境変数の暗号文。管理画面で設定する |

環境変数の「機密値」を選ぶと、Windowsユーザー単位の暗号化（DPAPI）で値を保護し、`secretEnv` に暗号文を保存します。保存済みの機密値は編集画面の空欄を維持すれば引き継げます。「機密値」を外して通常の環境変数に変えるときは、値を入れ直してください。既存の平文の環境変数は、同じ行で「機密値」を選び保存すると暗号化されます。通常の環境変数、アプリ引数、JVMオプションは平文で保存します。

同じWindowsユーザー環境で設定を復元するには `apps.json` をバックアップします。別の環境へ移した場合は、パスを確認し、復元できない機密値を設定画面で入力し直してください。Javaアプリが機密値をログに出力する場合は、アプリ側でもログの設定を確認してください。

### 起動と停止

- **`start`**: 起動から2秒間見守ります。その間に失敗すると、終了コードと出力の末尾を示します。`--wait`を付けると、[起動完了](#起動完了の確認)まで待ちます（`restart`も同じ）。
- **`stop`**: アプリに正常終了を頼み（Ctrl+Cと同じ）、10秒待ちます。終わらなければエラーになり、アプリは動き続けます。
- **`stop --force`**: 終了処理をさせず、子プロセスごと強制終了します。起動や再起動の途中なら、それも取りやめます（`start_cancelled`）。
- **`restart`**: `stop`と同じように止めてから起動します。止まらなければ、起動せずにエラーになります。

`status --json`の`state`は、`running`（実行中）、`stopped`（停止）、`failed`（頼んでいないのに0以外で終了）のどれかです。`stdoutLog`と`stderrLog`は、その起動の最新ファイルのパスです。分割したファイルや以前の起動は「[コンソールログ](#コンソールログ)」から参照できます。

### ビルドしてから起動する

`build`を設定すると、「ビルド → 起動」や「停止 → ビルド → 起動」を1回の操作で行えます。管理画面では、設定の「ビルド」で指定できます。

```json
"build": { "command": "gradlew.bat bootJar", "timeoutSeconds": 600, "workingDirectory": "C:\\work\\my-app" }
```

| 項目 | 既定値 | 内容 |
|---|---|---|
| `command` | | `cmd.exe`で実行する1行のコマンド。`mvn package -DskipTests`や`./gradlew bootJar`のようにも書ける |
| `timeoutSeconds` | 600 | 制限時間（秒）。1〜3600 |
| `workingDirectory` | アプリの作業フォルダ | 実行するフォルダの絶対パス |

- 「ビルドして起動」「ビルドして再起動」やCLIの`--build`で頼んだときだけ実行します。普通の起動、自動再起動、一括操作ではビルドしません。
- 再起動では、アプリを止めてからビルドします。Windowsでは、動いているアプリのjarを安全に差し替えられないためです。ビルドに失敗すると、アプリは止まったままになります。
- 失敗すると起動せず、`build_failed`と終了コード、出力の末尾を示します。制限時間を過ぎると`build_timeout`になります。
- ビルド中は`status --json`などに`buildingSince`が入ります。「ビルドを中止」や`stop`で中止できます。CLIを途中で閉じても、ビルドと起動は続きます。`daemon stop`を実行すると、ビルドも中止します。
- jarやクラスのフォルダがまだなくても、`build`があれば登録できます。一覧では「未ビルド」と表示します。
- アプリの`env`と、`jdk`を指定していれば`JAVA_HOME`を引き継ぎます。機密環境変数は、ビルドの出力に残るおそれがあるため渡しません。同じ名前の変数がWindows側にあっても渡しません。
- Gradleは、次のビルドを速くするためのプロセス（Gradle Daemon）を残します。一覧では「そのほかのJava」に表示されます。残したくない場合は、コマンドに`--no-daemon`を付けてください。
- 残る出力は最新の1回分です。ログ画面の「最新のビルド」か`logs <app-id> --build`で読めます。

### グループと一括操作

設定の「グループ」（`group`）に同じ名前を付けたアプリを、まとめて起動・停止・再起動できます。1つのアプリが入れるグループは1つです。

```powershell
./target/release/java-manager.exe start --group backend --wait
./target/release/java-manager.exe restart --group backend
./target/release/java-manager.exe stop --all
```

- 対象のアプリを同時に操作します。起動の順番は決められません。データベースなどより先に起動すると落ちるアプリには、[自動再起動](#異常終了したときの自動再起動)を設定してください。
- 起動は実行中のアプリを、停止は動いていないアプリを「対象外」として飛ばします。再起動は実行中のアプリだけが対象で、止まっているアプリは起動しません。
- 停止すると、自動再起動を待っているアプリの予定も取りやめます。`stop --all`は、登録を消した後も動いているアプリも止めます。
- 同時に起動するアプリの予定ポートが重なる場合は、先に登録したほうだけを起動し、もう一方は`port_conflict`にします。`--allow-port-conflict`を付けると、重複を調べずに起動します。
- 一部が失敗しても、残りのアプリの操作は続けます。1つでも失敗すると、CLIの終了コードは1、`error.code`は`partial_failure`になります。グループが見つからなければ`group_not_found`になり、何も操作しません。

`--json`の結果には、アプリごとの`outcome`（`succeeded`・`skipped`・`failed`）が入ります。`status`は、成功なら操作後、対象外なら操作前の状態です。

```json
{
  "error": { "code": "partial_failure", "message": "1個のアプリを起動できませんでした（成功1、対象外1、失敗1）" },
  "operation": "start",
  "group": "backend",
  "succeeded": 1,
  "skipped": 1,
  "failed": 1,
  "results": [
    { "id": "api", "name": "受注API", "outcome": "succeeded", "status": { "id": "api", "state": "running", "pid": 5616 } },
    { "id": "auth", "name": "認証", "outcome": "skipped", "status": { "id": "auth", "state": "running", "pid": 4120 } },
    { "id": "batch", "name": "集計", "outcome": "failed", "error": { "code": "port_conflict", "message": "..." } }
  ]
}
```

`status`には、ほかに`status <app-id> --json`と同じ項目が入ります。

### 起動完了の確認

Spring Bootなどは、起動してからリクエストを受け付けるまでに時間がかかります。`healthCheck`を設定すると、準備ができたかどうかを常駐プロセスが1秒ごとに確かめます。管理画面では、設定の「起動完了の確認」で指定できます。

```json
"healthCheck": { "type": "http", "url": "http://127.0.0.1:8080/actuator/health", "expectedStatus": 200, "timeoutSeconds": 60 }
"healthCheck": { "type": "tcp", "port": 8080, "timeoutSeconds": 60 }
```

- **`http`**: `url`へGETを送り、応答が`expectedStatus`（既定は200）なら準備完了です。`url`に使えるのは、`http://`で始まるこのPC（`localhost`、`127.0.0.1`、`[::1]`）のURLだけです。リダイレクトは追いません。HTTPSのアプリには`tcp`を使ってください。
- **`tcp`**: `port`で待ち受けが始まれば準備完了です。
- どちらも、アプリ自身かその子プロセスが待ち受けているポートだけを対象にします。
- `timeoutSeconds`は1〜600で、既定は60です。過ぎてもアプリは止めず、確認を続けます。
- 一度準備ができたら、終了するまで確認しません。稼働中の監視には使えません。
- 設定の変更は、次の起動から使われます。

`status --json`などの`readiness`に、結果が入ります。`state`は`running`のままです。`healthCheck`を設定していないアプリと、動いていないアプリには`readiness`がありません。

| `readiness` | 表示 | 意味 |
|---|---|---|
| `starting` | 起動中（準備待ち） | まだ準備ができていない |
| `ready` | 稼働中 | 準備ができた |
| `timedOut` | 準備未確認（時間切れ） | 時間内に確認できなかった。あとで準備ができれば`ready`になる |

```powershell
./target/release/java-manager.exe start my-app --wait --json
```

`--wait`は、時間切れなら`ready_timeout`（アプリは動き続けます）、準備の前に終了したら`app_start_failed`で失敗します。`healthCheck`がなければ、付けないときと同じです。

### 異常終了したときの自動再起動

`autoRestart`を設定すると、頼んでいないのに0以外で終了したアプリを、常駐プロセスが自動で起動し直します。既定ではOFFです。管理画面では、設定の「自動再起動」で指定できます。

```json
"autoRestart": { "maxRetries": 3, "delaySeconds": 2 }
```

- `maxRetries`は最大回数（1〜20、既定は3）、`delaySeconds`は最初の再起動までの秒数（1〜300、既定は2）です。待ち時間は1回ごとに2倍になり、上限は300秒です。
- `stop`で止めたときと、終了コード0で終わったときは再起動しません。手動の起動から2秒以内に落ちたときも、エラーを示すだけです。
- 予定ポートの重複などで起動できなかった場合も、1回と数えます。
- 60秒動き続けると、回数は0に戻ります。`healthCheck`を設定したアプリでは、準備ができていることも条件です。
- 再起動を待っている間に取りやめるには、`stop`を実行するか、管理画面の「再起動をやめる」を押します。設定をOFFにしても取りやめます。
- 常駐プロセスが動いていない間に終了したアプリは、再起動しません。サインアウトやPCの再起動の前に立てた予定も使いません。

自動再起動が関わっている間は、`status --json`などに`autoRestart`が入ります。`state`の値は変わりません（待っている間は`failed`）。

```json
"autoRestart": { "attempt": 1, "maxRetries": 3, "nextRetryAt": "2026-12-31T03:00:04Z", "exhausted": false }
```

`attempt`は何回目の再起動か、`nextRetryAt`は次に起動する時刻（待っていなければ`null`）です。上限まで失敗すると`exhausted`が`true`になります。起動できなかったときは、`lastError`に理由が入ります。

### このツールで起動していないJavaを止める

```powershell
./target/release/java-manager.exe stop --pid 5616         # 対象を表示し、確認してから強制終了する
./target/release/java-manager.exe stop --pid 5616 --yes   # 確認を省く
```

終了処理は動かず、子プロセスは残ります。PIDの使い回しで別のプロセスを止めないよう、起動時刻も照合します。

## テストとCI

CLIとMCPの結合テストは本物のJavaを起動するため、JDK 11以降と、その場所を示す環境変数`JAVA_HOME`が必要です。

CIと同じ検証（スキーマ確認・`cargo fmt`・`cargo clippy`・Rustのユニット/結合テスト・GUIテスト・フロントエンドビルド）をまとめて実行するには、次を使います。

```powershell
./scripts/check.ps1                  # lint・テスト・フロントエンドビルドを一括実行
./scripts/check.ps1 -BuildInstaller  # Windowsインストーラーのビルドまで含めて実行
```

個別に実行する場合:

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace               # 通信、常駐プロセス、Java/Git/MCP結合テスト
npm test --prefix apps/desktop       # GUIコンポーネントテスト
npm run build --prefix apps/desktop  # TypeScript型チェックとフロントエンドビルド
```

GitHub Actions（[`.github/workflows/ci.yml`](.github/workflows/ci.yml)）では、`main` 向けの Pull Request と push に対して `windows-latest` 上でフロントエンド検証、Rust lint・結合テスト、および NSIS インストーラーのビルド検証が自動実行されます。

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
