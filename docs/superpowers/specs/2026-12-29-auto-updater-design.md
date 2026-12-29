# アプリ内自動アップデート機能（#30）設計案

対象は Issue #30。Tauri v2 公式アップデーター（`tauri-plugin-updater`）と GitHub Releases 自動配信ワークフローにより、署名検証付きの安全なアプリ内アップデートを実現する。

## セキュリティと配布構成

- **署名公開鍵のビルド時固定**: 公開鍵はビルド時環境変数 `JPM_UPDATER_PUBKEY`（`option_env!`）でのみバイナリに埋め込み、ランタイムでの差し替えを許さない。更新確認先エンドポイントも公式 GitHub Releases の `latest.json`（`https://github.com/zeki-soft/java-process-manager/releases/latest/download/latest.json`）に固定する。
- **未構成ビルドでの安全なフォールバック**: ローカル開発ビルドや PR 検証ビルドなど `JPM_UPDATER_PUBKEY` が未設定のビルドでは、起動時の自動確認は静かにスキップし、手動の「更新を確認」でもクラッシュせず「このビルドでは自動更新が無効」と案内する。
- **CI とリリースの分離**:
  - 通常・PR CI 向け: `npm run build:installer`（`tauri.installer.conf.json`、署名鍵不要）
  - 署名付きリリース向け: `npm run build:release-installer`（`tauri.release.conf.json`、`createUpdaterArtifacts: true` で NSIS インストーラーと `.sig` を生成）

## 安全な更新フロー（Java アプリ継続稼働）

1. 管理画面起動時にバックグラウンドで 1 回 `check_update` を実行（オフライン・未構成・失敗時はサイレント無視）。
2. トップバーの「更新を確認」からいつでも手動確認できる。新しいバージョンがあれば通知バナーと「今すぐ更新」ボタンを表示する。
3. 「今すぐ更新」実行時（`install_update`）：
   - `update.download(...)` でインストーラーのダウンロードと minisign 署名検証を完了する。
   - 検証成功後、インストール直前に `launch::stop` で常駐プロセス（`java-managerd.exe`）を安全停止する（起動中の Java アプリはそのまま稼働継続）。
   - `update.install(bytes)` で NSIS インストーラーを起動し、更新完了後にアプリを再起動する（再起動時に新版の常駐プロセスが稼働中の Java アプリを引き継ぐ）。

## GitHub Releases 自動配信（`.github/workflows/release.yml`）

- `v*` タグの push（または手動実行）で起動し、Secrets の `TAURI_SIGNING_PRIVATE_KEY`（＋任意パスワード）と公開鍵 `TAURI_UPDATER_PUBKEY` を使ってビルド・署名・`scripts/generate-latest-json.mjs` による `latest.json` 生成・GitHub Release 公開を自動化する。
