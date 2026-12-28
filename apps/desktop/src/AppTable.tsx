import { type ReactNode, useState } from "react";
import { type AppOverview, type BackendError, restartApp, startApp, stopApp, toBackendError } from "./backend";
import { formatExitCode, formatPorts, formatTime } from "./format";

const FILTERS = [
  ["all", "すべて"],
  ["running", "実行中"],
  ["stopped", "停止"],
  ["failed", "異常終了"],
] as const;
const STATE_LABELS = { running: "実行中", stopped: "停止", failed: "異常終了" } as const;
/** まだ動いていることを前提にした失敗。終了したら当てはまらない。 */
const STOP_FAILURES = ["stop_timeout", "stop_failed"];

type Props = {
  apps: AppOverview[];
  appsFile: string;
  trayErrors?: Record<string, BackendError>;
  disabled: boolean;
  refresh: () => Promise<void>;
  showLogs: (app: AppOverview) => void;
  showSettings: (app: AppOverview) => void;
};

export function AppTable({ apps, appsFile, trayErrors, disabled, refresh, showLogs, showSettings }: Props) {
  const [filter, setFilter] = useState<(typeof FILTERS)[number][0]>("all");
  const [pending, setPending] = useState<Record<string, string | undefined>>({});
  const [failures, setFailures] = useState<Record<string, BackendError | undefined>>({});

  const run = async (id: string, label: string, operation: () => Promise<unknown>) => {
    setPending((all) => ({ ...all, [id]: label }));
    setFailures((all) => ({ ...all, [id]: undefined }));
    try {
      await operation();
    } catch (error) {
      setFailures((all) => ({ ...all, [id]: toBackendError(error) }));
    }
    // 新しい状態を読み終えるまで、古い状態のボタンを押せないようにする。
    await refresh();
    setPending((all) => ({ ...all, [id]: undefined }));
  };

  if (apps.length === 0) {
    return (
      <div className="box empty">
        <p>登録したアプリはまだありません。「アプリを追加」で登録できます。</p>
        <code>{appsFile}</code>
      </div>
    );
  }

  const shown = apps.filter((app) => filter === "all" || app.state === filter);
  return (
    <>
      <div className="filters">
        {FILTERS.map(([value, label]) => (
          <button
            key={value}
            type="button"
            aria-pressed={filter === value}
            onClick={() => setFilter(value)}
          >
            {label} {value === "all" ? apps.length : apps.filter((app) => app.state === value).length}
          </button>
        ))}
      </div>
      <div className="box">
        <table>
          <thead>
            <tr>
              <th>アプリ</th>
              <th>状態</th>
              <th>PID</th>
              <th>ポート</th>
              <th>起動時刻</th>
              <th aria-label="操作" />
            </tr>
          </thead>
          {shown.map((app) => (
            <AppRow
              key={app.id}
              app={app}
              pending={pending[app.id]}
              failure={pending[app.id] ? undefined : (trayErrors?.[app.id] ?? failures[app.id])}
              disabled={disabled}
              showLogs={() => showLogs(app)}
              showSettings={() => showSettings(app)}
              run={(label, operation) => void run(app.id, label, operation)}
            />
          ))}
        </table>
        {shown.length === 0 && <p className="empty">この状態のアプリはありません</p>}
      </div>
    </>
  );
}

type RowProps = {
  app: AppOverview;
  pending: string | undefined;
  failure: BackendError | undefined;
  disabled: boolean;
  showLogs: () => void;
  showSettings: () => void;
  run: (label: string, operation: () => Promise<unknown>) => void;
};

function AppRow({ app, pending, failure, disabled, showLogs, showSettings, run }: RowProps) {
  const running = app.state === "running";
  const locked = disabled || pending !== undefined;
  const isStopFailure = failure !== undefined && STOP_FAILURES.includes(failure.code);
  const visibleFailure = failure && (!isStopFailure || running) ? failure : undefined;

  const details: ReactNode[] = [];
  if (app.configError) details.push(<p key="config">{app.configError}</p>);
  if (visibleFailure) {
    details.push(
      <div key="failure" role="alert">
        <pre>{visibleFailure.message}</pre>
        {isStopFailure && (
          <button
            type="button"
            className="danger"
            disabled={locked}
            onClick={() => run("強制終了中…", () => stopApp(app.id, true))}
          >
            強制終了
          </button>
        )}
      </div>,
    );
  }

  return (
    <tbody>
      <tr>
        <td>
          <span>{app.name}</span>
          <small>{app.workingDirectory}</small>
          {app.registered === false && <small>登録情報なし</small>}
        </td>
        <td>
          <State app={app} pending={pending} />
        </td>
        <td className="number">{app.pid ?? "-"}</td>
        <td className="number">{formatPorts(app.ports)}</td>
        <td className="number">{running ? formatTime(app.startedAt) : "-"}</td>
        <td className="actions">
          <button type="button" onClick={showLogs}>ログ</button>
          <button type="button" disabled={locked || app.registered === false} onClick={showSettings}>設定</button>
          {running ? (
            <>
              <button
                type="button"
                disabled={locked || app.configError !== null || app.registered === false}
                onClick={() => run("再起動中…", () => restartApp(app.id))}
              >
                再起動
              </button>
              <button
                type="button"
                disabled={locked}
                onClick={() => run("停止中…", () => stopApp(app.id, false))}
              >
                停止
              </button>
            </>
          ) : (
            <button
              type="button"
              disabled={locked || app.configError !== null}
              onClick={() => run("起動中…", () => startApp(app.id))}
            >
              起動
            </button>
          )}
        </td>
      </tr>
      {details.length > 0 && (
        <tr className="details">
          <td colSpan={6}>{details}</td>
        </tr>
      )}
    </tbody>
  );
}

function State({ app, pending }: { app: AppOverview; pending: string | undefined }) {
  if (pending) return <span className="state busy">{pending}</span>;
  if (app.configError && app.state === "stopped") return <span className="state failed">設定エラー</span>;
  return (
    <>
      <span className={`state ${app.state}`}>{STATE_LABELS[app.state]}</span>
      {app.state === "failed" && (
        <small>
          終了コード {formatExitCode(app.exitCode)}・{formatTime(app.exitedAt)}
        </small>
      )}
      {app.stopReason === "unknown" && <small>終了コード不明</small>}
    </>
  );
}
