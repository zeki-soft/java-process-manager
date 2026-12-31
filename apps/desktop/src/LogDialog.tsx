import { useEffect, useRef, useState } from "react";
import {
  type AppOverview, type LogLine, type LogPage, type LogRun, type LogSearchResult, type LogStream,
  logPage, logRuns, openLogFolder, saveLogText, searchLog, toBackendError,
} from "./backend";
import { BUILD_RUN, latestRun } from "./build";
import { isNarrowed, LogConsole, LogSearchBar, useLogFilter, useLogSearch } from "./LogView";

const NO_LINES: LogLine[] = [];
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
  /** 絞り込んでいる間は、ページではなく、起動のログ全体から探した結果を示す。 */
  const [found, setFound] = useState<LogSearchResult | null>(null);
  const [searching, setSearching] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [saveState, setSaveState] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const isBuild = run === BUILD_RUN;
  const filter = useLogFilter();
  const { applied } = filter;
  const whole = isNarrowed(applied);
  const live = (run === "" || isBuild) && (whole || (part === null && end === null));
  const view = whole ? found : page;
  const search = useLogSearch(filter, view?.lines ?? NO_LINES, view?.patternError ?? null);

  useEffect(() => { dialog.current?.showModal(); }, []);

  useEffect(() => {
    let active = true;
    let timer: ReturnType<typeof setTimeout>;
    let known: string | null = null;
    setSearching(whole);
    const load = async () => {
      const startedAt = performance.now();
      try {
        const list = await logRuns(app.id);
        if (!active) return;
        setRuns(list);
        const id = run || latestRun(list);
        if (run && !list.some((item) => item.id === run)) {
          throw new Error("選んだ履歴は保存期間または容量の上限に達して削除されました。");
        }
        if (whole) {
          // 起動し直したら、前の起動の結果と比べない。
          const revision: string | null = known && known.startsWith(`${id} `) ? known.slice(`${id} `.length) : null;
          const next: LogSearchResult | null = id ? await searchLog(app.id, id, stream, applied, revision) : null;
          if (!active) return;
          if (next) known = `${id} ${next.revision}`;
          if (next || !id) setFound(next);
        } else {
          const next = id ? await logPage(app.id, id, stream, part, end, applied) : null;
          if (!active) return;
          setPage(next);
        }
        setError(null);
      } catch (error) {
        if (active) setError(toBackendError(error).message);
      } finally {
        if (active) {
          setSearching(false);
          // 大きなログを、休みなく調べ続けない。
          const delay = Math.max(1000, (performance.now() - startedAt) * 5);
          if (live) timer = setTimeout(load, delay);
        }
      }
    };
    void load();
    return () => {
      active = false;
      clearTimeout(timer);
    };
  }, [app.id, run, stream, part, end, live, whole, applied]);

  const resetPage = () => {
    setPage(null);
    setFound(null);
    setError(null);
    setSaveState(null);
  };

  const save = async () => {
    if (!view) return;
    setSaving(true);
    setSaveState(null);
    try {
      if (await saveLogText(view.lines.map((line) => line.text).join("\n"))) setSaveState("表示中のログを保存しました。");
    } catch (error) {
      setSaveState(toBackendError(error).message);
    } finally {
      setSaving(false);
    }
  };

  const openFolder = async () => {
    setSaveState(null);
    try {
      await openLogFolder(app.id, run || (latestRun(runs) ?? null));
    } catch (error) {
      setSaveState(toBackendError(error).message);
    }
  };

  const scope = isBuild ? "このビルドのログ全体" : "この起動のログ全体";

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
            <select disabled={whole} value={part ?? ""} onChange={(event) => {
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
        </div>
        <LogSearchBar search={search} />
        {whole && (searching || found) && !(view?.patternError && !applied.minLevel) && (
          <p className="footnote" role="status">
            {searching || !found
              ? `${scope}を調べています…`
              : found.matchedLines > found.lines.length
                ? `${scope}で条件に合う${found.matchedLines.toLocaleString()}行のうち、新しい${found.lines.length.toLocaleString()}行を表示しています`
                : `${scope}から、条件に合う${found.matchedLines.toLocaleString()}行を表示しています`}
          </p>
        )}
        {error && <p className="warning" role="alert">{error}</p>}
        {view?.warning && <p className="warning" role="status">{view.warning}</p>}
        {view && view.totalLines > 0 ? (
          <LogConsole
            search={search}
            viewport={viewport}
            className="console-output"
            follow={live}
          />
        ) : !error && (
          <p className="console-output empty">{!runs || ((run || latestRun(runs)) && !view) ? "読み込み中…" : "この出力のログはありません。"}</p>
        )}
      </div>
      <div className="dialog-footer log-footer">
        <div className="log-pager">
          <button type="button" disabled={whole || !page?.start || !!error} onClick={() => {
            if (!run) setRun(latestRun(runs) ?? "");
            setEnd(page?.start ?? null);
            resetPage();
          }}>このファイルの前のページ</button>
          <button type="button" disabled={whole || end === null} onClick={() => { setEnd(null); resetPage(); }}>ファイルの末尾へ</button>
        </div>
        <div className="log-pager">
          {saveState && <span role="status">{saveState}</span>}
          <button type="button" onClick={() => void openFolder()}>フォルダを開く</button>
          <button type="button" className="btn-primary" disabled={!view?.lines.length || saving || !!error} onClick={() => void save()}>表示を保存…</button>
        </div>
      </div>
    </dialog>
  );
}
