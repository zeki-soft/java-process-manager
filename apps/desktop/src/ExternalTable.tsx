import { useEffect, useRef, useState } from "react";
import {
  type BackendError, type Imported, type JavaProcess, gitLabel, importProcess, stopExternal, toBackendError,
} from "./backend";
import { formatTime, UNKNOWN } from "./format";
import { PortLinks } from "./OpenLink";
import { ProcessName } from "./ProcessName";
import { isHighLoad, type LoadHistory, StartedCell, UsageCell } from "./usage";

type Props = {
  processes: JavaProcess[];
  load: LoadHistory;
  disabled: boolean;
  refresh: () => Promise<void>;
  /** 読み取った内容で、登録の画面を開く。 */
  register: (imported: Imported, displayName: string | null) => void;
};

/** 登録できない理由。できるなら `undefined`。 */
function registerBlocker({ name, command, startedAt }: JavaProcess): string | undefined {
  if (!/^javaw?\.exe$/i.test(name)) return "java.exe か javaw.exe で起動したものだけを登録できます";
  if (command === null || startedAt === null) return "起動コマンドか起動時刻を読めないため、登録できません";
  return undefined;
}

export function ExternalTable({ processes, load, disabled, refresh, register }: Props) {
  const [target, setTarget] = useState<JavaProcess | null>(null);
  const [stopping, setStopping] = useState<number | null>(null);
  const [importing, setImporting] = useState(false);
  const [failure, setFailure] = useState<BackendError | null>(null);

  const startRegister = async ({ pid, startedAt, displayName }: JavaProcess) => {
    setFailure(null);
    if (startedAt === null) return;
    setImporting(true);
    try {
      register(await importProcess(pid, startedAt), displayName ?? null);
    } catch (error) {
      setFailure(toBackendError(error));
    }
    setImporting(false);
  };

  const stop = async ({ pid, startedAt }: JavaProcess) => {
    setTarget(null);
    setFailure(null);
    if (startedAt === null) return;
    setStopping(pid);
    try {
      await stopExternal(pid, startedAt);
    } catch (error) {
      setFailure(toBackendError(error));
    }
    await refresh();
    setStopping(null);
  };

  if (processes.length === 0 && !failure) {
    return <p className="box empty">ほかに動いているJavaはありません</p>;
  }
  return (
    <div className="box">
      <p className="warning">
        このツールで起動したものではありません。止めると、保存していないデータが失われることがあります。
        外部起動のJavaの標準出力と標準エラーは取得できません。
      </p>
      {failure && (
        <pre role="alert" className="failure">
          {failure.message}
        </pre>
      )}
      <table className="external-table">
        <colgroup>
          <col className="col-app" />
          <col className="col-usage" />
          <col className="col-pid" />
          <col className="col-port" />
          <col className="col-time" />
          <col className="col-ext-actions" />
        </colgroup>
        <thead>
          <tr>
            <th>名前</th>
            <th>CPU / メモリ</th>
            <th className="cell-pid">PID</th>
            <th>ポート</th>
            <th>起動時刻</th>
            <th aria-label="操作" />
          </tr>
        </thead>
        <tbody>
          {processes.map((process) => (
            <tr key={process.pid}>
              <td title={process.command ?? undefined}>
                <div className="app-title">
                  <span className="app-name">{process.displayName ?? process.name}</span>
                  {process.displayName && (
                    <span className="process-origin">({process.name})</span>
                  )}
                  <ProcessName
                    pid={process.pid}
                    name={process.name}
                    displayName={process.displayName}
                    registered={false}
                    disabled={disabled}
                    refresh={refresh}
                  />
                  {process.git && (
                    <span className="git-badge" title={process.git.worktreePath}>
                      {gitLabel(process.git)}
                    </span>
                  )}
                  {process.workingDirectoryMissing && (
                    <span className="git-badge missing">削除済みフォルダ</span>
                  )}
                </div>
                <small className="path-line" title={process.workingDirectory ?? undefined}>
                  {process.workingDirectory ?? `作業フォルダ ${UNKNOWN}`}
                </small>
              </td>
              <UsageCell
                cpuPercent={process.cpuPercent}
                memoryBytes={process.memoryBytes}
                high={isHighLoad(load, process)}
              />
              <td className="number mono cell-pid">{process.pid}</td>
              <td className="number mono cell-ports"><PortLinks ports={process.ports} /></td>
              <StartedCell startedAt={process.startedAt} uptimeSeconds={process.uptimeSeconds} />
              <td className="actions">
                <button
                  type="button"
                  title={registerBlocker(process)}
                  disabled={disabled || importing || registerBlocker(process) !== undefined}
                  onClick={() => void startRegister(process)}
                >
                  登録…
                </button>
                <button
                  type="button"
                  className="danger"
                  // 起動時刻が分からないと、確認した相手と同じかを照合できない。
                  disabled={disabled || stopping !== null || process.startedAt === null}
                  onClick={() => setTarget(process)}
                >
                  {stopping === process.pid ? "強制終了中…" : "強制終了…"}
                </button>
              </td>
            </tr>
          ))}
        </tbody>
      </table>
      {target && (
        <ConfirmDialog
          process={target}
          disabled={disabled}
          onCancel={() => setTarget(null)}
          onConfirm={() => void stop(target)}
        />
      )}
    </div>
  );
}

type DialogProps = {
  process: JavaProcess;
  disabled: boolean;
  onCancel: () => void;
  onConfirm: () => void;
};

function ConfirmDialog({ process, disabled, onCancel, onConfirm }: DialogProps) {
  const dialog = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    dialog.current?.showModal();
  }, []);
  const label = process.displayName
    ? `${process.displayName} / ${process.name}`
    : process.name;
  return (
    <dialog className="confirm-dialog" ref={dialog} aria-labelledby="confirm-title" onClose={onCancel}>
      <header className="dialog-header">
        <h2 id="confirm-title">
          {label}（PID {process.pid}）を強制終了しますか？
        </h2>
      </header>
      <div className="dialog-body">
        <p>終了処理は動きません。保存していないデータは失われます。</p>
        <dl>
          <dt>作業フォルダ</dt>
          <dd className="mono">{process.workingDirectory ?? UNKNOWN}</dd>
          <dt>起動時刻</dt>
          <dd className="mono">{formatTime(process.startedAt)}</dd>
          <dt>コマンド</dt>
          <dd className="command">{process.command ?? UNKNOWN}</dd>
        </dl>
      </div>
      <div className="dialog-footer">
        <button type="button" autoFocus onClick={onCancel}>
          キャンセル
        </button>
        <button type="button" className="danger" disabled={disabled} onClick={onConfirm}>
          強制終了
        </button>
      </div>
    </dialog>
  );
}
