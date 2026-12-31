import { useEffect, useState } from "react";
import { AppTable } from "./AppTable";
import { groupsOf } from "./Batch";
import {
  type AppOverview,
  type UpdateCheckResult,
  checkUpdate,
  fetchAutostart,
  installUpdate,
  setAutostart,
  toBackendError,
} from "./backend";
import { ExternalTable } from "./ExternalTable";
import { LogDialog } from "./LogDialog";
import { LogPreviewPane } from "./LogPreviewPane";
import { McpDialog } from "./McpDialog";
import { type ImportSource, SettingsDialog } from "./SettingsDialog";
import { useOverview } from "./useOverview";

const LABELS = {
  connecting: "接続中…",
  connected: "バックエンド接続済み",
  disconnected: "未接続",
} as const;

export default function App() {
  const { overview, load, updatedAt, connection, refresh, connect } = useOverview();
  const [logApp, setLogApp] = useState<{ app: AppOverview; build?: boolean } | null>(null);
  const [settings, setSettings] = useState<{ app: AppOverview | null; imported?: ImportSource } | null>(null);
  const [mcpOpen, setMcpOpen] = useState(false);
  const [previewOpen, setPreviewOpen] = useState(false);
  const [previewHeight, setPreviewHeight] = useState(230);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [autostart, setAutostartState] = useState<boolean | null>(null);
  const [autostartBusy, setAutostartBusy] = useState(false);
  const [autostartError, setAutostartError] = useState<string | null>(null);
  const [updateChecking, setUpdateChecking] = useState(false);
  const [updateInstalling, setUpdateInstalling] = useState(false);
  const [updateState, setUpdateState] = useState<UpdateCheckResult | null>(null);
  const [updateError, setUpdateError] = useState<string | null>(null);
  const disabled = connection.state !== "connected";
  const apps = overview?.apps ?? [];

  useEffect(() => {
    let active = true;
    void fetchAutostart()
      .then((value) => {
        if (active && typeof value === "boolean") setAutostartState(value);
      })
      .catch(() => {});
    // 起動時にバックグラウンドで1回だけ更新を確認する。更新ありのときだけバナーを出す。
    void checkUpdate()
      .then((result) => {
        if (active && result && result.status === "available") {
          setUpdateState(result);
        }
      })
      .catch(() => {});
    return () => {
      active = false;
    };
  }, []);

  useEffect(() => {
    if (apps.length === 0) {
      if (selectedId !== null) setSelectedId(null);
      return;
    }
    if (selectedId && apps.some((item) => item.id === selectedId)) return;
    if (previewOpen) {
      const preferred = apps.find((item) => item.state === "running") ?? apps[0];
      setSelectedId(preferred.id);
    }
  }, [apps, selectedId, previewOpen]);

  const toggleAutostart = async (next: boolean) => {
    setAutostartBusy(true);
    setAutostartError(null);
    try {
      const saved = await setAutostart(next);
      setAutostartState(saved);
    } catch (error) {
      setAutostartError(toBackendError(error).message);
    } finally {
      setAutostartBusy(false);
    }
  };

  const runUpdateCheck = async () => {
    setUpdateChecking(true);
    setUpdateError(null);
    try {
      const result = await checkUpdate();
      if (result) setUpdateState(result);
    } catch (error) {
      setUpdateError(toBackendError(error).message);
    } finally {
      setUpdateChecking(false);
    }
  };

  const runInstallUpdate = async () => {
    setUpdateInstalling(true);
    setUpdateError(null);
    try {
      await installUpdate();
    } catch (error) {
      setUpdateError(toBackendError(error).message);
      setUpdateInstalling(false);
    }
  };

  const togglePreview = () => {
    setPreviewOpen((open) => {
      const next = !open;
      if (next && !selectedId && apps.length > 0) {
        const preferred = apps.find((item) => item.state === "running") ?? apps[0];
        setSelectedId(preferred.id);
      }
      return next;
    });
  };

  const runningCount = apps.filter((item) => item.state === "running").length;
  const failedCount = apps.filter((item) => item.state === "failed").length;
  const stoppedCount = apps.length - runningCount - failedCount;

  return (
    <div className="workbench">
      <header className="topbar">
        <div className="topbar-left">
          <div className="brand">
            <span className="brand-mark" aria-hidden="true">J</span>
            <h1>Java Process Manager</h1>
          </div>
          {overview && (
            <div className="summary-strip" aria-label="稼働サマリ">
              <span className="summary-item running">実行中 {runningCount}</span>
              <span className="summary-item">停止 {stoppedCount}</span>
              {failedCount > 0 && <span className="summary-item failed">異常 {failedCount}</span>}
            </div>
          )}
        </div>
        <div className="topbar-right">
          <button
            type="button"
            className="btn-ghost"
            disabled={updateChecking || updateInstalling}
            onClick={() => void runUpdateCheck()}
          >
            {updateChecking ? "更新を確認中…" : "更新を確認"}
          </button>
          <button type="button" className="btn-ghost" onClick={() => setMcpOpen(true)}>
            MCP接続…
          </button>
          <button
            type="button"
            className={`btn-toggle${previewOpen ? " active" : ""}`}
            aria-pressed={previewOpen}
            onClick={togglePreview}
          >
            ログプレビュー
          </button>
          {autostart !== null && (
            <label className="autostart-toggle">
              <input
                type="checkbox"
                checked={autostart}
                disabled={autostartBusy}
                onChange={(event) => void toggleAutostart(event.target.checked)}
              />
              ログオン時に自動起動
            </label>
          )}
          <span role="status" className={`state connection-badge ${connection.state}`}>
            {LABELS[connection.state]}
          </span>
        </div>
      </header>

      {(connection.state === "disconnected" ||
        overview?.configError ||
        autostartError ||
        updateState ||
        updateError) && (
        <div className="banners">
          {updateState?.status === "available" && (
            <div className="notice update-banner" role="status">
              <div className="update-banner-text">
                <p>
                  新しいバージョン <strong>v{updateState.version}</strong> が利用可能です（現在 v{updateState.currentVersion}）。
                  更新中も起動中のJavaアプリは動き続けます。
                </p>
                {updateState.body && <small>{updateState.body}</small>}
              </div>
              <div className="update-banner-actions">
                <button
                  type="button"
                  className="btn-primary"
                  disabled={updateInstalling}
                  onClick={() => void runInstallUpdate()}
                >
                  {updateInstalling ? "更新を適用中…" : "今すぐ更新"}
                </button>
                <button
                  type="button"
                  disabled={updateInstalling}
                  onClick={() => setUpdateState(null)}
                >
                  あとで
                </button>
              </div>
            </div>
          )}
          {updateState?.status === "upToDate" && (
            <div className="notice info-banner" role="status">
              <p>最新バージョンです（v{updateState.currentVersion}）。</p>
              <button type="button" onClick={() => setUpdateState(null)}>閉じる</button>
            </div>
          )}
          {updateState?.status === "unconfigured" && (
            <div className="notice info-banner" role="status">
              <p>{updateState.reason}</p>
              <button type="button" onClick={() => setUpdateState(null)}>閉じる</button>
            </div>
          )}
          {updateError && (
            <div className="notice" role="alert">
              <p>{updateError}</p>
              <button type="button" onClick={() => setUpdateError(null)}>閉じる</button>
            </div>
          )}
          {connection.state === "disconnected" && (
            <div className="notice">
              <p>
                {overview && updatedAt && `最新ではありません（${updatedAt.toLocaleTimeString("ja-JP")} 時点）。`}
                {connection.error.message}
              </p>
              <button type="button" onClick={() => void connect()}>
                再接続
              </button>
            </div>
          )}
          {overview?.configError && (
            <div className="notice">
              <p>{overview.configError}</p>
            </div>
          )}
          {autostartError && (
            <div className="notice" role="alert">
              <p>{autostartError}</p>
            </div>
          )}
        </div>
      )}

      <div className="workspace">
        <main className="main-pane">
          {overview && (
            <>
              <section className="panel" aria-labelledby="apps-title">
                <div className="section-heading">
                  <h2 id="apps-title">登録したアプリ</h2>
                  <button
                    type="button"
                    className="btn-primary"
                    disabled={disabled}
                    onClick={() => setSettings({ app: null })}
                  >
                    アプリを追加
                  </button>
                </div>
                <AppTable
                  apps={overview.apps}
                  load={load}
                  appsFile={overview.appsFile}
                  trayErrors={overview.trayErrors}
                  selectedId={selectedId}
                  disabled={disabled}
                  refresh={refresh}
                  onSelect={(id) => setSelectedId(id)}
                  showLogs={(app, build) => setLogApp({ app, build })}
                  showSettings={(app) => setSettings({ app })}
                />
              </section>

              <section className="panel" aria-labelledby="external-title">
                <div className="section-heading">
                  <h2 id="external-title">
                    そのほかのJava <span className="count-tag">{overview.external.length}</span>
                  </h2>
                </div>
                <ExternalTable
                  processes={overview.external}
                  load={load}
                  disabled={disabled}
                  refresh={refresh}
                  register={(imported, name) => setSettings({
                    app: null,
                    imported: { imported, name, usedIds: overview.apps.map((app) => app.id) },
                  })}
                />
                {overview.unreadableCount > 0 && (
                  <p className="footnote">
                    権限不足などで、Javaかどうか確認できないプロセスが{overview.unreadableCount}個あります。
                  </p>
                )}
              </section>
            </>
          )}
        </main>

        {previewOpen && (
          <LogPreviewPane
            apps={apps}
            selectedId={selectedId}
            height={previewHeight}
            onSelect={setSelectedId}
            onOpenFull={(app) => setLogApp({ app })}
            onResize={setPreviewHeight}
            onClose={() => setPreviewOpen(false)}
          />
        )}
      </div>

      {overview && (
        <footer className="statusbar">
          <span className="status-path" title={overview.appsFile}>設定: {overview.appsFile}</span>
          <span className="status-meta">
            {updatedAt ? `最終更新 ${updatedAt.toLocaleTimeString("ja-JP")}` : ""}
          </span>
        </footer>
      )}

      {logApp && <LogDialog app={logApp.app} build={logApp.build} onClose={() => setLogApp(null)} />}
      {mcpOpen && <McpDialog apps={apps} onClose={() => setMcpOpen(false)} />}
      {settings && <SettingsDialog app={settings.app} source={settings.imported} groups={groupsOf(apps)} onClose={() => setSettings(null)} onSaved={() => {
        setSettings(null);
        void refresh();
      }} />}
    </div>
  );
}
