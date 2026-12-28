import { type FormEvent, useEffect, useRef, useState } from "react";
import {
  type AppOverview, type AppSettings, type BackendError, type SettingsPath, type SettingsView,
  appSettings, deleteAppSettings, pickAppPath, saveAppSettings, toBackendError,
} from "./backend";

type EnvRow = { key: number; name: string; value: string; protected: boolean; originalName?: string };

export function SettingsDialog({ app, onClose, onSaved }: { app: AppOverview | null; onClose: () => void; onSaved: () => void }) {
  const id = app?.id ?? null;
  const dialog = useRef<HTMLDialogElement>(null);
  const nextKey = useRef(0);
  const [reload, setReload] = useState(0);
  const [view, setView] = useState<SettingsView | null>(null);
  const [form, setForm] = useState<AppSettings | null>(null);
  const [mode, setMode] = useState<"jar" | "class">("jar");
  const [ports, setPorts] = useState("");
  const [env, setEnv] = useState<EnvRow[]>([]);
  const [busy, setBusy] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const [warnings, setWarnings] = useState<string[]>([]);
  const [error, setError] = useState<BackendError | null>(null);

  useEffect(() => { dialog.current?.showModal(); }, []);
  useEffect(() => {
    let active = true;
    void appSettings(id).then((snapshot) => {
      if (!active) return;
      const data = snapshot.config;
      setView(snapshot);
      setForm(data);
      setPorts(data?.ports?.join(", ") ?? "");
      setMode(data?.mainClass ? "class" : "jar");
      const rows: EnvRow[] = [];
      for (const [name, value] of Object.entries(data?.env ?? {})) {
        rows.push({ key: rows.length, name, value, protected: false });
      }
      for (const name of snapshot.protectedEnv) {
        rows.push({ key: rows.length, name, value: "", protected: true, originalName: name });
      }
      nextKey.current = rows.length;
      setEnv(rows);
    }).catch((error) => { if (active) setError(toBackendError(error)); });
    return () => { active = false; };
  }, [id, reload]);

  const touch = () => {
    setWarnings([]);
    setError(null);
    setDeleting(false);
  };
  const change = (fields: Partial<AppSettings>) => {
    touch();
    setForm((current) => current && { ...current, ...fields });
  };
  const choose = async (field: SettingsPath) => {
    setBusy(true);
    try {
      const path = await pickAppPath(field);
      if (path !== null) change({ [field]: path });
    } catch (error) {
      setError(toBackendError(error));
    } finally {
      setBusy(false);
    }
  };

  const updateEnv = (key: number, fields: Partial<EnvRow>) => {
    touch();
    setEnv((all) => all.map((row) => row.key === key ? { ...row, ...fields } : row));
  };
  const submit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (!view || !form || busy) return;
    setError(null);
    const portStrings = ports.split(/[\s,]+/).filter(Boolean);
    const portNumbers = portStrings.map(Number);
    const names = env.map((row) => row.name.toUpperCase());
    if (portStrings.some((value) => !/^\d+$/.test(value)) || portNumbers.some((port) => port < 1 || port > 65535) || new Set(portNumbers).size !== portNumbers.length) {
      setError({ code: "config_invalid", message: "予定TCPポートには、重複のない1〜65535の番号を指定してください。" });
      return;
    }
    if (names.includes("") || new Set(names).size !== names.length) {
      setError({ code: "config_invalid", message: "環境変数名の空欄または重複があります。" });
      return;
    }
    setBusy(true);
    try {
      const result = await saveAppSettings({
        revision: view.revision,
        originalId: id,
        config: {
          ...form,
          name: form.name || null,
          jdk: form.jdk || null,
          jar: mode === "jar" ? form.jar : null,
          mainClass: mode === "class" ? form.mainClass : null,
          classpath: mode === "class" ? form.classpath : [],
          ports: portNumbers,
          env: Object.fromEntries(env.filter((row) => !row.protected).map((row) => [row.name, row.value])),
        },
        protectedEnv: Object.fromEntries(env.filter((row) => row.protected).map((row) => [
          row.name, row.value === "" && row.originalName === row.name ? null : row.value,
        ])),
        acceptPortWarnings: warnings.length > 0,
      });
      if (result.saved) onSaved();
      else setWarnings(result.warnings);
    } catch (error) {
      setError(toBackendError(error));
    } finally {
      setBusy(false);
    }
  };
  const remove = async () => {
    if (!id || !view || busy) return;
    setBusy(true);
    setError(null);
    try {
      await deleteAppSettings(id, view.revision);
      onSaved();
    } catch (error) {
      setError(toBackendError(error));
    } finally {
      setBusy(false);
    }
  };

  return (
    <dialog className="settings-dialog" ref={dialog} aria-labelledby="settings-title" onClose={onClose} onCancel={(event) => { if (busy) event.preventDefault(); }}>
      <header>
        <h2 id="settings-title">{app ? `${app.name}の設定` : "アプリを追加"}</h2>
        <button type="button" disabled={busy} onClick={onClose}>閉じる</button>
      </header>
      {error && <p role="alert" className="warning">{error.message}</p>}
      {error?.code === "settings_changed" && (
        <button type="button" onClick={() => {
          setView(null);
          setForm(null);
          touch();
          setReload((value) => value + 1);
        }}>設定を読み直す</button>
      )}
      {view?.configError && <p role="alert" className="warning">{view.configError}</p>}
      {!view && !error && <p role="status">設定を読み込み中…</p>}
      <form onSubmit={(event) => void submit(event)}>
        {form && !deleting && (
          <fieldset disabled={busy} className="settings-fields">
            <div className="settings-grid">
              <label>表示名<input value={form.name ?? ""} onChange={(e) => change({ name: e.target.value })} /></label>
              <label>アプリID<input value={form.id} required readOnly={id !== null} maxLength={64}
                onChange={(e) => change({ id: e.target.value })} /></label>
            </div>
            <PathField label="JDKのフォルダ" value={form.jdk ?? ""} placeholder="JAVA_HOME または PATH" onChange={(jdk) => change({ jdk })} browse={() => void choose("jdk")} />
            <PathField label="作業フォルダ" value={form.workingDirectory} required onChange={(workingDirectory) => change({ workingDirectory })} browse={() => void choose("workingDirectory")} />
            <label>起動方法<select value={mode} onChange={(e) => { touch(); setMode(e.target.value === "jar" ? "jar" : "class"); }}>
              <option value="jar">jarファイル</option>
              <option value="class">クラスパスとメインクラス</option>
            </select></label>
            {mode === "jar" ? <PathField label="jarファイル" value={form.jar ?? ""} required onChange={(jar) => change({ jar })} browse={() => void choose("jar")} /> : (
              <>
                <label>メインクラス<input required value={form.mainClass ?? ""} onChange={(e) => change({ mainClass: e.target.value })} /></label>
                <StringRows title="クラスパス" values={form.classpath} required change={(classpath) => change({ classpath })} />
              </>
            )}
            <details>
              <summary>引数・環境変数・ポート</summary>
              <div className="settings-fields">
                <StringRows title="JVMオプション" values={form.jvmOptions} change={(jvmOptions) => change({ jvmOptions })} />
                <StringRows title="アプリ引数" values={form.args} change={(args) => change({ args })} />
                <fieldset className="settings-list">
                  <legend>環境変数</legend>
                  {env.map((row, index) => (
                    <div key={row.key} className="settings-env-row">
                      <input aria-label={`環境変数名 ${index + 1}`} placeholder="名前" required value={row.name} onChange={(e) => updateEnv(row.key, { name: e.target.value })} />
                      <input aria-label={`環境変数の値 ${index + 1}`} type={row.protected ? "password" : "text"} autoComplete={row.protected ? "new-password" : "off"}
                        placeholder={row.protected && row.originalName === row.name ? "保存済み。空欄で維持" : "値"}
                        value={row.value} onChange={(e) => updateEnv(row.key, { value: e.target.value })} />
                      <label className="checkbox-label"><input type="checkbox" checked={row.protected} onChange={(e) => updateEnv(row.key, { protected: e.target.checked })} />機密値</label>
                      <button type="button" aria-label={`環境変数 ${index + 1} を削除`} onClick={() => { touch(); setEnv((all) => all.filter((item) => item.key !== row.key)); }}>削除</button>
                    </div>
                  ))}
                  <button type="button" onClick={() => {
                    touch();
                    const key = nextKey.current++;
                    setEnv((rows) => [...rows, { key, name: "", value: "", protected: false }]);
                  }}>環境変数を追加</button>
                </fieldset>
                <div className="settings-grid">
                  <label>予定TCPポート<input value={ports} placeholder="8080, 8443" onChange={(e) => { touch(); setPorts(e.target.value); }} /></label>
                  <label>ログの保持期間（日）<input type="number" min="1" max="365" placeholder="7" value={form.logRetentionDays ?? ""}
                    onChange={(e) => change({ logRetentionDays: e.target.value === "" ? null : Number(e.target.value) })} /></label>
                </div>
              </div>
            </details>
          </fieldset>
        )}
        {warnings.length > 0 && <ul className="warning" role="alert">{warnings.map((warning, index) => <li key={index}>{warning}</li>)}</ul>}
        {deleting && <div className="warning">
          <p>「{app?.name}」（{id}）の登録を削除しますか？</p>
          {app?.state === "running" && <p>実行中のJavaは動き続けます。</p>}
          <div className="settings-footer">
            <button type="button" disabled={busy} onClick={() => setDeleting(false)}>キャンセル</button>
            <button type="button" disabled={busy} className="danger" onClick={() => void remove()}>登録を削除する</button>
          </div>
        </div>}
        {!deleting && view && (
          <div className="settings-footer">
            {app && <button type="button" disabled={busy} className="danger" onClick={() => setDeleting(true)}>登録を削除…</button>}
            {form && <button type="submit" disabled={busy || error?.code === "settings_changed"}>
              {busy ? "処理中…" : warnings.length > 0 ? "警告を確認して保存" : "保存"}
            </button>}
          </div>
        )}
      </form>
    </dialog>
  );
}

function PathField({ label, value, required, placeholder, onChange, browse }: {
  label: string; value: string; required?: boolean; placeholder?: string;
  onChange: (value: string) => void; browse: () => void;
}) {
  return (
    <div className="settings-path">
      <label>{label}<input value={value} required={required} placeholder={placeholder} onChange={(e) => onChange(e.target.value)} /></label>
      <button type="button" aria-label={`${label}を選択`} onClick={browse}>参照…</button>
    </div>
  );
}

function StringRows({ title, values, required = false, change }: {
  title: string; values: string[]; required?: boolean; change: (values: string[]) => void;
}) {
  return (
    <fieldset className="settings-list">
      <legend>{title}</legend>
      {values.map((value, index) => (
        <div className="settings-argument" key={index}>
          <textarea rows={1} aria-label={`${title} ${index + 1}`} required={required} value={value}
            onChange={(e) => change(values.map((item, i) => i === index ? e.target.value : item))} />
          <button type="button" aria-label={`${title} ${index + 1} を削除`} onClick={() => change(values.filter((_, i) => i !== index))}>削除</button>
        </div>
      ))}
      <button type="button" onClick={() => change([...values, ""])}>{title}を追加</button>
    </fieldset>
  );
}
