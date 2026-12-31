import { Fragment, type ReactNode, useState } from "react";
import {
  type AppOverview, type BackendError, type BatchOperation, type LaunchOptions,
  batchApps, gitLabel, restartApp, startApp, stopApp, toBackendError,
} from "./backend";
import { BATCH_LABELS, BatchButtons, BatchConfirm, batchTargets, groupsOf } from "./Batch";
import { isUnbuilt, appState, formatClock, formatExitCode, formatPorts, formatTime, restartNote } from "./format";
import { OpenLink, PortLinks } from "./OpenLink";
import { ProcessName } from "./ProcessName";
import { linkUrl } from "./quickOpen";
import { isHighLoad, type LoadHistory, StartedCell, UsageCell } from "./usage";

const FILTERS = [
  ["all", "すべて"],
  ["running", "実行中"],
  ["stopped", "停止"],
  ["failed", "異常終了"],
] as const;
/** まだ動いていることを前提にした失敗。終了したら当てはまらない。 */
const STOP_FAILURES = ["stop_timeout", "stop_failed"];
const CANCELLING = "中止中…";
const ALL_GROUPS = "all";
const UNGROUPED = "none";
/** グループの名前が、上の2つと同じでも区別できるようにする。 */
const groupKey = (group: string | undefined) => (group ? `group:${group}` : UNGROUPED);

/** `constructor` のようなIDで、オブジェクトの組み込みの値を取り出さない。 */
const own = <T,>(record: Record<string, T> | undefined, id: string): T | undefined =>
  record && Object.hasOwn(record, id) ? record[id] : undefined;

type Props = {
  apps: AppOverview[];
  load: LoadHistory;
  appsFile: string;
  trayErrors?: Record<string, BackendError>;
  selectedId?: string | null;
  disabled: boolean;
  refresh: () => Promise<void>;
  onSelect?: (id: string) => void;
  showLogs: (app: AppOverview, build?: boolean) => void;
  showSettings: (app: AppOverview) => void;
};

type FailureState = {
  error: BackendError;
  action: "start" | "restart" | "stop";
  /** やり直すときに、ビルドも行う。 */
  build?: boolean;
};

export function AppTable({
  apps,
  load,
  appsFile,
  trayErrors,
  selectedId,
  disabled,
  refresh,
  onSelect,
  showLogs,
  showSettings,
}: Props) {
  const [filter, setFilter] = useState<(typeof FILTERS)[number][0]>("all");
  const [pending, setPending] = useState<Record<string, string | undefined>>({});
  const [failures, setFailures] = useState<Record<string, FailureState | undefined>>({});
  const [groupFilter, setGroupFilter] = useState(ALL_GROUPS);
  const [batching, setBatching] = useState(false);
  const [batchNotice, setBatchNotice] = useState<{ text: string; failed: boolean } | null>(null);
  const [confirming, setConfirming] = useState<BatchOperation | null>(null);

  const run = async (
    id: string,
    label: string,
    action: "start" | "restart" | "stop",
    operation: () => Promise<unknown>,
    build = false,
  ) => {
    setPending((all) => ({ ...all, [id]: label }));
    setFailures((all) => ({ ...all, [id]: undefined }));
    try {
      await operation();
    } catch (error) {
      const failure = toBackendError(error);
      // 利用者が中止したので、失敗としては示さない。
      if (failure.code !== "build_cancelled" && failure.code !== "start_cancelled") {
        setFailures((all) => ({ ...all, [id]: { error: failure, action, build } }));
      }
    }
    // 新しい状態を読み終えるまで、古い状態のボタンを押せないようにする。
    await refresh();
    setPending((all) => ({ ...all, [id]: undefined }));
  };

  const runBatch = async (operation: BatchOperation, group: string | null) => {
    const label = BATCH_LABELS[operation];
    const title = `${group ?? "全体"}の${label}`;
    const ids = batchTargets(apps, operation, group).map((app) => app.id);
    const forTargets = <T,>(value: T) => Object.fromEntries(ids.map((id) => [id, value]));
    setConfirming(null);
    setBatchNotice(null);
    setBatching(true);
    setPending((all) => ({ ...all, ...forTargets(`${label}中…`) }));
    setFailures((all) => ({ ...all, ...forTargets(undefined) }));
    try {
      const result = await batchApps(operation, group);
      const failed = result.results.filter((item) => item.outcome === "failed");
      setFailures((all) => ({
        ...all,
        ...Object.fromEntries(failed.map(({ id, error }) => [id, error && { error, action: operation }])),
      }));
      // 絞り込みで行が隠れていても、どのアプリが失敗したかが分かるようにする。
      const names = failed.length > 0 ? `（${failed.map((item) => item.name).join("、")}）` : "";
      setBatchNotice({
        text: `${title}: 成功${result.succeeded}、対象外${result.skipped}、失敗${result.failed}${names}`,
        failed: failed.length > 0,
      });
    } catch (error) {
      setBatchNotice({ text: `${title}: ${toBackendError(error).message}`, failed: true });
    }
    await refresh();
    setPending((all) => ({ ...all, ...forTargets(undefined) }));
    setBatching(false);
  };

  if (apps.length === 0) {
    return (
      <div className="box empty">
        <p>登録したアプリはまだありません。「アプリを追加」で登録できます。</p>
        <code>{appsFile}</code>
      </div>
    );
  }

  const groups = groupsOf(apps);
  const keys = groups.map(groupKey);
  if (groups.length > 0 && apps.some((app) => !app.group)) keys.push(UNGROUPED);
  // 選んだグループがなくなったら、すべてを表示する。
  const selectedGroup = keys.includes(groupFilter) ? groupFilter : ALL_GROUPS;
  const inGroup = apps.filter((app) => selectedGroup === ALL_GROUPS || groupKey(app.group) === selectedGroup);
  const shown = inGroup.filter((app) => filter === "all" || app.state === filter);
  const sections = groups.length === 0
    ? [{ group: undefined, members: shown }]
    : [...groups, undefined]
        .map((group) => ({ group, members: shown.filter((app) => groupKey(app.group) === groupKey(group)) }))
        .filter(({ members }) => members.length > 0);

  const renderRow = (app: AppOverview) => {
    const localFailure = own(failures, app.id);
    const trayError = own(trayErrors, app.id);
    const failure = own(pending, app.id)
      ? undefined
      : trayError
        ? { error: trayError, action: app.state === "running" ? "restart" as const : "start" as const }
        : localFailure;
    return (
      <AppRow
        key={app.id}
        app={app}
        highLoad={isHighLoad(load, app)}
        selected={selectedId === app.id}
        pending={own(pending, app.id)}
        failure={failure}
        disabled={disabled}
        refresh={refresh}
        onSelect={() => onSelect?.(app.id)}
        showLogs={(build) => showLogs(app, build)}
        showSettings={() => showSettings(app)}
        run={(label, action, operation, build) => void run(app.id, label, action, operation, build)}
      />
    );
  };
  return (
    <>
      <div className="table-toolbar">
        <div className="filters segmented" role="group" aria-label="状態で絞り込み">
          {FILTERS.map(([value, label]) => (
            <button
              key={value}
              type="button"
              aria-pressed={filter === value}
              onClick={() => setFilter(value)}
            >
              {label} {value === "all" ? inGroup.length : inGroup.filter((app) => app.state === value).length}
            </button>
          ))}
        </div>
        {groups.length > 0 && (
          <select
            aria-label="グループで絞り込み"
            value={selectedGroup}
            onChange={(event) => setGroupFilter(event.target.value)}
          >
            <option value={ALL_GROUPS}>すべてのグループ</option>
            {keys.map((key, index) => <option key={key} value={key}>{groups[index] ?? "グループなし"}</option>)}
          </select>
        )}
        <BatchButtons
          apps={apps}
          group={null}
          disabled={disabled || batching}
          onSelect={(operation) => (operation === "start" ? void runBatch(operation, null) : setConfirming(operation))}
        />
      </div>
      {batchNotice && (
        <div className={batchNotice.failed ? "notice" : "notice info-banner"} role={batchNotice.failed ? "alert" : "status"}>
          <span>{batchNotice.text}</span>
          <button type="button" aria-label="結果を閉じる" onClick={() => setBatchNotice(null)}>閉じる</button>
        </div>
      )}
      <div className="box">
        <table className="app-table">
          <colgroup>
            <col className="col-app" />
            <col className="col-state" />
            <col className="col-usage" />
            <col className="col-pid" />
            <col className="col-port" />
            <col className="col-time" />
            <col className="col-actions" />
          </colgroup>
          <thead>
            <tr>
              <th>アプリ</th>
              <th>状態</th>
              <th>CPU / メモリ</th>
              <th className="cell-pid">PID</th>
              <th>ポート</th>
              <th>起動時刻</th>
              <th aria-label="操作" />
            </tr>
          </thead>
          {sections.map(({ group, members }) => (
            <Fragment key={groupKey(group)}>
              {groups.length > 0 && (
                <GroupHeading
                  apps={apps.filter((app) => groupKey(app.group) === groupKey(group))}
                  group={group}
                  disabled={disabled || batching}
                  onSelect={(operation) => void runBatch(operation, group ?? null)}
                />
              )}
              {members.map(renderRow)}
            </Fragment>
          ))}
        </table>
        {shown.length === 0 && <p className="empty">この状態のアプリはありません</p>}
      </div>
      {confirming && (
        <BatchConfirm
          operation={confirming}
          targets={batchTargets(apps, confirming, null)}
          disabled={disabled || batching}
          onCancel={() => setConfirming(null)}
          onConfirm={() => void runBatch(confirming, null)}
        />
      )}
    </>
  );
}

type HeadingProps = {
  apps: AppOverview[];
  group: string | undefined;
  disabled: boolean;
  onSelect: (operation: BatchOperation) => void;
};

function GroupHeading({ apps, group, disabled, onSelect }: HeadingProps) {
  return (
    <tbody className="group-heading">
      <tr>
        <th colSpan={7} scope="rowgroup">
          <div className="group-heading-content">
            <span className="group-name">{group ?? "グループなし"}</span>
            <span className="group-count">
              実行中 {apps.filter((app) => app.state === "running").length}/{apps.length}
            </span>
            {group !== undefined && <BatchButtons apps={apps} group={group} disabled={disabled} onSelect={onSelect} />}
          </div>
        </th>
      </tr>
    </tbody>
  );
}

type RowProps = {
  app: AppOverview;
  highLoad: boolean;
  selected: boolean;
  pending: string | undefined;
  failure: FailureState | undefined;
  disabled: boolean;
  refresh: () => Promise<void>;
  onSelect: () => void;
  showLogs: (build?: boolean) => void;
  showSettings: () => void;
  run: (label: string, action: "start" | "restart" | "stop", operation: () => Promise<unknown>, build?: boolean) => void;
};

function AppRow({ app, highLoad, selected, pending, failure, disabled, refresh, onSelect, showLogs, showSettings, run }: RowProps) {
  const running = app.state === "running";
  const building = Boolean(app.buildingSince);
  const locked = disabled || building || pending !== undefined;
  const unbuilt = isUnbuilt(app);
  const error = failure?.error;
  const isStopFailure = error !== undefined && STOP_FAILURES.includes(error.code);
  const visibleError = error && (!isStopFailure || running) ? error : undefined;
  const isPortConflict = visibleError?.code === "port_conflict";
  const conflictAction = failure?.action === "restart" || running ? "restart" : "start";
  const launch = (action: "start" | "restart", options: LaunchOptions = {}) => {
    const label = options.build ? "ビルド中…" : action === "restart" ? "再起動中…" : "起動中…";
    const operation = action === "restart" ? restartApp : startApp;
    run(label, action, () => operation(app.id, options), options.build);
  };

  const details: ReactNode[] = [];
  if (app.orphanedWorktree) {
    details.push(
      <p key="orphan" className="warning" role="alert">
        削除済みワークツリーの残存プロセスです。必要に応じて停止してください。
      </p>,
    );
  }
  if (unbuilt && !building && !visibleError) {
    details.push(<p key="config" className="notice">jarやクラスがまだありません。ビルドすると起動できます。</p>);
  } else if (app.configError && !unbuilt) {
    details.push(<p key="config">{app.configError}</p>);
  }
  if (app.autoRestart?.lastError) {
    details.push(
      <div key="restart">
        <p>前回の自動再起動では起動できませんでした。</p>
        <pre>{app.autoRestart.lastError}</pre>
      </div>,
    );
  }
  if (app.portWarnings && app.portWarnings.length > 0 && !isPortConflict) {
    details.push(
      <ul key="ports" className="warning">
        {app.portWarnings.map((warning, index) => <li key={index}>{warning}</li>)}
      </ul>,
    );
  }
  if (app.autoRestart?.nextRetryAt) {
    details.push(
      <div key="waiting">
        <p className="notice">{formatClock(app.autoRestart.nextRetryAt)}に自動で再起動します。</p>
        <button
          type="button"
          disabled={locked}
          onClick={() => run("取りやめ中…", "stop", () => stopApp(app.id, false))}
        >
          再起動をやめる
        </button>
      </div>,
    );
  }
  if (visibleError) {
    details.push(
      <div key="failure" role="alert">
        <pre>{visibleError.message}</pre>
        {isStopFailure && (
          <button
            type="button"
            className="danger"
            disabled={locked}
            onClick={() => run("強制終了中…", "stop", () => stopApp(app.id, true))}
          >
            強制終了
          </button>
        )}
        {isPortConflict && (
          <button
            type="button"
            disabled={locked}
            onClick={() => launch(conflictAction, { allowPortConflict: true, ...(failure?.build && { build: true }) })}
          >
            {conflictAction === "restart" ? "警告を無視して再起動" : "警告を無視して起動"}
          </button>
        )}
        {(visibleError.code === "build_failed" || visibleError.code === "build_timeout") && (
          <button type="button" onClick={() => showLogs(true)}>ビルドのログ</button>
        )}
      </div>,
    );
  }

  return (
    <tbody className={selected ? "selected-group" : undefined}>
      <tr className={selected ? "selectable selected" : "selectable"} onClick={onSelect}>
        <td>
          <div className="app-title">
            <span className="app-name">{app.displayName ?? app.name}</span>
            {app.displayName && app.displayName !== app.name && (
              <span className="process-origin">({app.name})</span>
            )}
            {running && app.pid !== null && (
              <ProcessName
                pid={app.pid}
                name={app.name}
                displayName={app.displayName}
                registered
                disabled={locked}
                refresh={refresh}
              />
            )}
            {app.git && (
              <span
                className={`git-badge${app.git.missing || app.orphanedWorktree ? " missing" : ""}`}
                title={app.git.worktreePath}
              >
                {gitLabel(app.git)}
              </span>
            )}
            {app.orphanedWorktree && <span className="git-badge missing">削除済みワークツリー</span>}
          </div>
          {app.workingDirectory && (
            <small className="path-line" title={app.workingDirectory}>{app.workingDirectory}</small>
          )}
          {running && app.openUrls && app.openUrls.length > 0 && (
            <div className="app-links">
              {app.openUrls.map((link, index) => (
                <OpenLink key={index} url={linkUrl(link, app)} className="named">{link.name ?? link.url} ↗</OpenLink>
              ))}
            </div>
          )}
          {app.registered === false && <small className="muted-tag">登録情報なし</small>}
        </td>
        <td>
          <State app={app} pending={building && pending !== CANCELLING ? undefined : pending} />
        </td>
        {running ? (
          <UsageCell cpuPercent={app.cpuPercent} memoryBytes={app.memoryBytes} high={highLoad} />
        ) : (
          <td className="number mono">-</td>
        )}
        <td className="number mono cell-pid">{app.pid ?? "-"}</td>
        <td className="number mono cell-ports">
          {running ? <PortLinks ports={app.ports} links={app.openUrls} /> : app.configuredPorts && app.configuredPorts.length > 0 ? (
            <small className="mono">予定 {app.configuredPorts.join(", ")}</small>
          ) : formatPorts(app.ports)}
        </td>
        {running ? (
          <StartedCell startedAt={app.startedAt} uptimeSeconds={app.uptimeSeconds} />
        ) : (
          <td className="number mono">-</td>
        )}
        <td className="actions" onClick={(event) => event.stopPropagation()}>
          <button type="button" onClick={() => showLogs(building)}>ログ</button>
          <button type="button" disabled={locked || app.registered === false} onClick={showSettings}>設定</button>
          {building ? (
            <button
              type="button"
              className="danger"
              disabled={disabled || pending === CANCELLING}
              onClick={() => run(CANCELLING, "stop", () => stopApp(app.id, false))}
            >
              ビルドを中止
            </button>
          ) : running ? (
            <>
              <button
                type="button"
                disabled={locked || app.configError !== null || app.registered === false}
                onClick={() => launch("restart")}
              >
                再起動
              </button>
              <button
                type="button"
                className="danger"
                disabled={locked}
                onClick={() => run("停止中…", "stop", () => stopApp(app.id, false))}
              >
                停止
              </button>
            </>
          ) : (
            <button
              type="button"
              className="btn-primary"
              disabled={locked || app.configError !== null}
              onClick={() => launch("start")}
            >
              起動
            </button>
          )}
          {app.canBuild && !building && (
            <div className="build-action">
              <button
                type="button"
                className={unbuilt ? "btn-primary" : undefined}
                disabled={locked}
                onClick={() => launch(running ? "restart" : "start", { build: true })}
              >
                {running ? "ビルドして再起動" : "ビルドして起動"}
              </button>
            </div>
          )}
        </td>
      </tr>
      {details.length > 0 && (
        <tr className="details">
          <td colSpan={7}>{details}</td>
        </tr>
      )}
    </tbody>
  );
}

function State({ app, pending }: { app: AppOverview; pending: string | undefined }) {
  if (pending) return <span className="state busy">{pending}</span>;
  if (app.configError && !isUnbuilt(app) && app.state === "stopped") return <span className="state failed">設定エラー</span>;
  const { kind, label, note } = appState(app);
  const restart = restartNote(app);
  return (
    <>
      <span className={`state ${kind}`}>{label}</span>
      {note && <small>{note}</small>}
      {restart && <small>{restart}</small>}
      {app.state === "failed" && (
        <small>
          終了コード {formatExitCode(app.exitCode)}・{formatTime(app.exitedAt)}
        </small>
      )}
      {app.stopReason === "unknown" && <small>終了コード不明</small>}
    </>
  );
}
