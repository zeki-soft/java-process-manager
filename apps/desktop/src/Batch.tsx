import { useEffect, useRef } from "react";
import type { AppOverview, BatchOperation } from "./backend";

export const BATCH_LABELS: Record<BatchOperation, string> = { start: "起動", stop: "停止", restart: "再起動" };
const OPERATIONS = ["start", "stop", "restart"] as const;

/** 登録した順に、グループの名前を1つずつ並べる。 */
export const groupsOf = (apps: AppOverview[]) => [
  ...new Set(apps.flatMap((app) => (app.group ? [app.group] : []))),
];

/** 一括操作で実際に操作するアプリ。`crates/core/src/batch.rs` と同じ選び方にする。 */
export function batchTargets(apps: AppOverview[], operation: BatchOperation, group: string | null) {
  return apps.filter((app) => {
    if (group !== null && app.group !== group) return false;
    const running = app.state === "running";
    const building = Boolean(app.buildingSince);
    // ビルド中や自動再起動を待っているアプリは、止めないと後から起動してくる。
    if (operation === "stop") return running || building || Boolean(app.autoRestart?.nextRetryAt);
    return app.registered !== false && (operation === "restart" ? running : !running && !building);
  });
}

type ButtonsProps = {
  apps: AppOverview[];
  /** 全体なら `null`。 */
  group: string | null;
  disabled: boolean;
  onSelect: (operation: BatchOperation) => void;
};

export function BatchButtons({ apps, group, disabled, onSelect }: ButtonsProps) {
  return (
    <div className="batch-actions" role="group" aria-label={group === null ? "全体の一括操作" : `${group}の一括操作`}>
      {OPERATIONS.map((operation) => {
        const label = BATCH_LABELS[operation];
        return (
          <button
            key={operation}
            type="button"
            className={operation === "stop" ? "danger" : undefined}
            aria-label={group === null ? undefined : `${group}を${label}`}
            disabled={disabled || batchTargets(apps, operation, group).length === 0}
            onClick={() => onSelect(operation)}
          >
            {group !== null ? label : `すべて${label}${operation === "start" ? "" : "…"}`}
          </button>
        );
      })}
    </div>
  );
}

type ConfirmProps = {
  operation: BatchOperation;
  targets: AppOverview[];
  disabled: boolean;
  onCancel: () => void;
  onConfirm: () => void;
};

export function BatchConfirm({ operation, targets, disabled, onCancel, onConfirm }: ConfirmProps) {
  const dialog = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    dialog.current?.showModal();
  }, []);
  const label = `すべて${BATCH_LABELS[operation]}`;
  return (
    <dialog className="confirm-dialog" ref={dialog} aria-labelledby="batch-title" onClose={onCancel}>
      <header className="dialog-header">
        <h2 id="batch-title">
          {targets.length}個のアプリを{label}しますか？
        </h2>
      </header>
      <div className="dialog-body">
        <p>
          グループや絞り込みに関係なく、次のアプリ
          {operation === "restart" ? "を正常終了させてから起動し直します。" : "に正常終了を頼みます。"}
        </p>
        <ul className="batch-targets">
          {targets.map((app) => <li key={app.id}>{app.displayName ?? app.name}</li>)}
        </ul>
      </div>
      <div className="dialog-footer">
        <button type="button" autoFocus onClick={onCancel}>
          キャンセル
        </button>
        <button type="button" className="danger" disabled={disabled} onClick={onConfirm}>
          {label}
        </button>
      </div>
    </dialog>
  );
}
