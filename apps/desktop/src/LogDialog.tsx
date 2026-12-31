import { useEffect, useRef, useState } from "react";
import { type AppOverview, type LogPage, type LogRun, type LogStream, logPage, logRuns, saveLogText, toBackendError } from "./backend";
import { BUILD_RUN, latestRun } from "./build";
import { LogConsole, LogSearchBar, useLogSearch } from "./LogView";

const runTime = new Intl.DateTimeFormat("ja-JP", { dateStyle: "short", timeStyle: "medium" });

type Props = {
  app: AppOverview;
  /** 最新のビルドの出力を開く。 */
  build?: boolean;
  onClose: () => void;
};

export function LogDialog({ app, build, onClose }: Props) {
  const dialog = useRef<HTMLDialogElement>(null);
  const viewport = useRef<HTMLPreElement>(null);
  const [runs, setRuns] = useState<LogRun[] | null>(null);
  const [run, setRun] = useState(build ? BUILD_RUN : "");
  const [stream, setStream] = useState<LogStream>("stdout");
  const [part, setPart] = useState<number | null>(null);
  const [end, setEnd] = useState<number | null>(null);
  const [page, setPage] = useState<LogPage | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [saveState, setSaveState] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const isBuild = run === BUILD_RUN;
  const live = (run === "" || isBuild) && part === null && end === null;
  const search = useLogSearch(page?.text ?? "");

  useEffect(() => { dialog.current?.showModal(); }, []);

  useEffect(() => {
    let active = true;
    let timer: ReturnType<typeof setTimeout>;
    const load = async () => {
      try {
        const list = await logRuns(app.id);
        if (!active) return;
        setRuns(list);
        const id = run || latestRun(list);
        if (run && !list.some((item) => item.id === run)) {
          throw new Error("選んだ履歴は保存期間または容量の上限に達して削除されました。");
        }
        const next = id ? await logPage(app.id, id, stream, part, end) : null;
        if (!active) return;
        setPage(next);
        setError(null);
      } catch (error) {
        if (active) setError(toBackendError(error).message);
      } finally {
        if (active && live) timer = setTimeout(load, 1000);
      }
    };
    void load();
    return () => {
      active = false;
      clearTimeout(timer);
    };
  }, [app.id, run, stream, part, end, live]);

  const resetPage = () => {
    setPage(null);
    setError(null);
    setSaveState(null);
  };

  const save = async () => {
    if (!page) return;
    setSaving(true);
    setSaveState(null);
    try {
      if (await saveLogText(page.text)) setSaveState("表示中のログを保存しました。");
    } catch (error) {
      setSaveState(toBackendError(error).message);
    } finally {
      setSaving(false);
    }
  };

  return (
    <dialog className="log-dialog" ref={dialog} aria-labelledby="log-title" onClose={onClose}>
      <header className="dialog-header">
        <h2 id="log-title">{app.name}のコンソールログ</h2>
        <button type="button" onClick={onClose}>閉じる</button>
      </header>
      <div className="dialog-body">
        <p className="footnote">ログには秘密情報が含まれることがあります。保存先や共有相手を確認してください。</p>
        <div className="log-controls">
          <label>
            起動履歴
            <select value={run} onChange={(event) => {
              setRun(event.target.value);
              setPart(null);
              setEnd(null);
              resetPage();
            }}>
              <option value="">最新の起動を追尾</option>
              {runs?.map((item) => (
                <option key={item.id} value={item.id}>
                  {item.startedAt ? runTime.format(new Date(item.startedAt)) : item.id === BUILD_RUN ? "最新のビルド" : "更新前のログ"}
                </option>
              ))}
            </select>
          </label>
          {/* ビルドの出力は1つにまとめてある。 */}
          {!isBuild && <div className="segmented" role="group" aria-label="出力の種類">
            {(["stdout", "stderr"] as const).map((value) => (
              <button key={value} type="button" aria-pressed={stream === value} onClick={() => {
                if (stream === value) return;
                setStream(value);
                setPart(null);
                setEnd(null);
                resetPage();
              }}>
                {value === "stdout" ? "標準出力 (stdout)" : "標準エラー (stderr)"}
              </button>
            ))}
          </div>}
          <label>
            ファイル
            <select value={part ?? ""} onChange={(event) => {
              const value = event.target.value;
              setPart(value === "" ? null : Number(value));
              if (!run && value !== "") setRun(latestRun(runs) ?? "");
              setEnd(null);
              resetPage();
            }}>
              <option value="">最新ファイル</option>
              {part !== null && !page?.segments.some((segment) => segment.part === part) && (
                <option value={part}>分割 {part + 1}</option>
              )}
              {page?.segments.filter((segment) => segment.part !== null).slice().reverse().map((segment) => (
                <option key={segment.part} value={segment.part!}>分割 {segment.part! + 1}</option>
              ))}
            </select>
          </label>
          <LogSearchBar search={search} />
        </div>
        {error && <p className="warning" role="alert">{error}</p>}
        {page?.warning && <p className="warning" role="status">{page.warning}</p>}
        {page?.text ? (
          <LogConsole
            search={search}
            viewport={viewport}
            className="console-output"
            follow={live}
          />
        ) : !error && (
          <p className="console-output empty">{!runs || ((run || latestRun(runs)) && !page) ? "読み込み中…" : "この出力のログはありません。"}</p>
        )}
      </div>
      <div className="dialog-footer log-footer">
        <div className="log-pager">
          <button type="button" disabled={!page?.start || !!error} onClick={() => {
            if (!run) setRun(latestRun(runs) ?? "");
            setEnd(page?.start ?? null);
            resetPage();
          }}>このファイルの前のページ</button>
          <button type="button" disabled={end === null} onClick={() => { setEnd(null); resetPage(); }}>ファイルの末尾へ</button>
        </div>
        <div className="log-pager">
          {saveState && <span role="status">{saveState}</span>}
          <button type="button" className="btn-primary" disabled={!page?.text || saving || !!error} onClick={() => void save()}>表示を保存…</button>
        </div>
      </div>
    </dialog>
  );
}
