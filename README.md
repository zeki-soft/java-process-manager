# Java Process Manager

Windows上のJavaアプリを、GUIとCLIの両方から管理するためのデスクトップアプリです。

現在は、CLIで実行中のJavaプロセスを一覧にできます。GUIは常駐プロセスへの接続状態だけを表示します。GUIでの一覧と、Javaアプリの起動・停止は、今後追加します。

## しくみ

```
GUI  (java-manager-desktop.exe) ─┐
                                 ├─ 名前付きパイプ ─ 常駐プロセス (java-managerd.exe)
CLI  (java-manager.exe) ─────────┘
```

- 管理の状態は、常駐プロセスだけが持ちます。GUIとCLIは常に同じ状態を見ます。
- 常駐プロセスは、GUIの起動時やCLIの`ping`・`list`実行時に自動で起動します。1ユーザーにつき1つだけ動きます。
- GUIを閉じても、常駐プロセスは動き続けます。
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

「バックエンド接続済み」と表示されれば成功です。`target/release`には、GUI・CLI・常駐プロセスの3つの実行ファイルができます。GUIとCLIは同じフォルダの`java-managerd.exe`を起動するので、別の場所に移すときは3つをまとめて移してください。

開発中は、`apps/desktop`で`npm run tauri dev`を実行すると、画面の変更がすぐに反映されます。

## CLI

```powershell
./target/release/java-manager.exe ping          # 接続を確認する（動いていなければ起動する）
./target/release/java-manager.exe ping --json   # {"pid":1234,"protocol":2,"version":"0.1.0"}
./target/release/java-manager.exe list          # 実行中のJavaプロセスを一覧にする
./target/release/java-manager.exe list --json
./target/release/java-manager.exe daemon stop   # 常駐プロセスを停止する
```

`--json`を付けると、失敗時も標準出力に`{"error":{"code":"...","message":"..."}}`を返します（引数の誤りだけは、標準エラー出力に文章で出ます）。

| 終了コード | 意味 |
|---|---|
| 0 | 成功 |
| 1 | 失敗 |
| 2 | 引数の誤り |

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
      "managed": false
    }
  ],
  "unreadableCount": 130
}
```

- 取得できない値は`null`（表では「不明」）です。管理者として動いているJavaなどで起こります。
- `ports`は、待ち受け中のTCPポートです。
- `managed`は、このツールから起動したものかどうかです。起動機能がまだないため、今は常に`false`です。
- `unreadableCount`は、権限不足などでJavaかどうか確認できなかったプロセスの数です。Windows自身のプロセスも含むので、0でなくても異常ではありません。
- `command`では、`password`、`secret`、`token`、`api-key`などの名前が付いた値を`***`に伏せます。**名前から秘密情報と分からない値は、そのまま表示されます。**

## テスト

CLIのテストは本物のJavaを起動するため、JDK 11以降が必要です。`JAVA_HOME`かPATHで見つかるようにしてください。


```powershell
cargo test --workspace                      # 通信、常駐プロセス、CLI
cargo clippy --workspace --all-targets
npm test --prefix apps/desktop              # 画面
```

## フォルダ構成

| 場所 | 内容 |
|---|---|
| `crates/core` | 通信、常駐プロセスの起動・停止、Javaプロセスの検出など、共通の管理機能 |
| `crates/daemon` | 常駐プロセス |
| `crates/cli` | CLI |
| `apps/desktop` | GUI（React + TypeScript）。Rust側は`src-tauri` |

## 困ったとき

- **ビルド時に「failed to remove file ... java-managerd.exe」と出る**: 常駐プロセスが実行ファイルを使用中です。`java-manager.exe daemon stop`で停止してから、ビルドし直してください。
- **更新しても古いバージョンが表示される、「バージョンが合いません」と出る**: 更新前の常駐プロセスが動いています。同じように停止してから、GUIの「再接続」を押してください。
- **「接続する権限がありません」と出る**: 管理者として起動した常駐プロセスが残っています。管理者のターミナルで`java-manager.exe daemon stop`を実行してください。
- **開発用とリリース用を同時に動かしたい**: 環境変数`JAVA_MANAGER_PIPE`に`\\.\pipe\java-manager-dev`のような別の名前を指定すると、常駐プロセスを分けられます。
