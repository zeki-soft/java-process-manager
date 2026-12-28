import { AppTable } from "./AppTable";
import { ExternalTable } from "./ExternalTable";
import { useOverview } from "./useOverview";

const LABELS = {
  connecting: "接続中…",
  connected: "バックエンド接続済み",
  disconnected: "未接続",
} as const;

export default function App() {
  const { overview, updatedAt, connection, refresh, connect } = useOverview();
  const disabled = connection.state !== "connected";

  return (
    <main>
      <header>
        <h1>Java Process Manager</h1>
        <span role="status" className={`state ${connection.state}`}>
          {LABELS[connection.state]}
        </span>
      </header>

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

      {overview && (
        <>
          <section aria-labelledby="apps-title">
            <h2 id="apps-title">登録したアプリ</h2>
            <AppTable
              apps={overview.apps}
              appsFile={overview.appsFile}
              trayErrors={overview.trayErrors}
              disabled={disabled}
              refresh={refresh}
            />
          </section>
          <section aria-labelledby="external-title">
            <h2 id="external-title">
              そのほかのJava <small>{overview.external.length}</small>
            </h2>
            <ExternalTable processes={overview.external} disabled={disabled} refresh={refresh} />
            {overview.unreadableCount > 0 && (
              <p className="footnote">
                権限不足などで、Javaかどうか確認できないプロセスが{overview.unreadableCount}個あります。
              </p>
            )}
          </section>
        </>
      )}
    </main>
  );
}
