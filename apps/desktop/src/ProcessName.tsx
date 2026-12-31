import { type FormEvent, useEffect, useRef, useState } from "react";
import { setProcessName, toBackendError } from "./backend";

type Props = {
  pid: number;
  /** 名前を付ける前から表示している名前。 */
  name: string;
  displayName: string | null | undefined;
  registered: boolean;
  disabled: boolean;
  refresh: () => Promise<void>;
};

/** 実行中のJavaに名前を付けるボタン。 */
export function ProcessName(props: Props) {
  const [open, setOpen] = useState(false);
  const label = `${props.displayName ?? props.name}に名前を付ける`;
  return (
    // 行を選ぶ操作にしない。
    <span className="process-name" onClick={(event) => event.stopPropagation()}>
      <button type="button" className="btn-ghost" aria-label={label} title="名前を付ける" disabled={props.disabled} onClick={() => setOpen(true)}>
        ✎
      </button>
      {open && <NameDialog {...props} onClose={() => setOpen(false)} />}
    </span>
  );
}

function NameDialog({ pid, name, displayName, registered, disabled, refresh, onClose }: Props & { onClose: () => void }) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [value, setValue] = useState(displayName ?? "");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    dialog.current?.showModal();
  }, []);

  const save = async (next: string | null) => {
    setBusy(true);
    setError(null);
    try {
      await setProcessName(pid, next);
    } catch (error) {
      setError(toBackendError(error).message);
      setBusy(false);
      return;
    }
    await refresh();
    onClose();
  };
  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (!busy && !disabled) void save(value.trim() || null);
  };

  return (
    <dialog className="confirm-dialog" ref={dialog} aria-labelledby="name-title" onClose={onClose}>
      <header className="dialog-header">
        <h2 id="name-title">{name}（PID {pid}）の名前</h2>
      </header>
      <form onSubmit={submit}>
        <div className="dialog-body">
          {error && <p role="alert" className="warning">{error}</p>}
          <input aria-label="名前" autoFocus maxLength={120} value={value} onChange={(event) => setValue(event.target.value)} />
          <p>
            この名前は、プロセスが終わると消えます。
            {registered && "ずっと使う名前は、設定の「表示名」で付けてください。"}
          </p>
        </div>
        <div className="dialog-footer">
          {displayName && (
            <button type="button" disabled={busy || disabled} onClick={() => void save(null)}>名前を外す</button>
          )}
          <button type="button" onClick={onClose}>キャンセル</button>
          <button type="submit" className="btn-primary" disabled={busy || disabled}>保存</button>
        </div>
      </form>
    </dialog>
  );
}
