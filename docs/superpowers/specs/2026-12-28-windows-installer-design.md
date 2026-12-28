# Windowsインストーラーと自動起動 設計案

対象は Issue #11。Windows 向けの配布用インストーラー、ログオン時自動起動、バックグラウンド管理プロセスの運用コマンド、および配布ドキュメントを整備する。

## インストーラーとアンインストール方針

- **Tauri v2 NSIS インストーラー（`currentUser`）**: 管理者権限不要で `%LOCALAPPDATA%\Programs\Java Process Manager` にインストールし、`java-manager-desktop.exe` と同じフォルダに `java-managerd.exe` と `java-manager.exe` を同梱する。OS 言語に応じて日本語・英語を表示する。
- **更新・アンインストール時の安全な停止**: NSIS フック（`NSIS_HOOK_PREINSTALL` / `NSIS_HOOK_PREUNINSTALL`）で `$INSTDIR\java-manager.exe daemon stop --json` を実行し、常駐プロセスによるファイルロックを防ぎつつ、起動中の Java アプリは動作を継続する。
- **設定とログの保存方針**: アンインストール時はアプリ本体と自動起動レジストリのみを削除し、登録設定（`%APPDATA%\java-manager`）およびログ・状態（`%LOCALAPPDATA%\java-manager`）は残す。再インストールやアップグレードで既存設定と DPAPI 保護値をそのまま引き継げる。完全削除したい場合の手順を README に明記する。

## ログオン時の自動起動

- **レジストリ登録**: `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` の値 `Java Process Manager` に `"\"<exe>\" --minimized"` を登録する。
- **トレイ常駐起動**: `--minimized` 付きで起動した場合はウィンドウを表示せず通知領域に常駐し、トレイアイコンの左クリックまたは右クリックメニューからいつでも管理画面を開ける。
- **切り替え手段**: 管理画面ヘッダーとトレイ右クリックメニューの両方から自動起動の ON/OFF を切り替えられ、アンインストール時はレジストリから自動削除する。

## バックグラウンド管理プロセスと配布上の注意

- **CLI コマンド整備**: `java-manager daemon start` / `daemon status`（未起動時は起動しない） / `daemon stop` をそろえ、常駐プロセスの確認・起動・停止を明示的に行えるようにする。
- **配布上の注意**: 未署名のインストーラーや実行ファイルに対する Windows Defender SmartScreen 警告・誤検知への対応、コード署名証明書の導入方法、および `java-managerd.exe` や `log-workers` に関する注意点を README に記載する。
