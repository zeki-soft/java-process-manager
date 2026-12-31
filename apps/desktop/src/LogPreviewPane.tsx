import { type MouseEvent as ReactMouseEvent, useEffect, useRef, useState } from "react";
import {
  type AppOverview, type LogLine, type LogPage, type LogStream,
  logPage, logRuns, openLogFolder, toBackendError,
} from "./backend";
import { latestRun } from "./build";
import { appState } from "./format";
import { isNarrowed, LogConsole, LogSearchBar, useLogFilter, useLogSearch } from "./LogView";

const NO_LINES: LogLine[] = [];

type Props = {
  apps: AppOverview[];
  selectedId: string | null;
  height: number;
  onSelect: (id: string) => void;
  onOpenFull: (app: AppOverview) => void;
  onResize: (height: number) => void;
  onClose: () => void;
};

export function LogPreviewPane({
  apps,
  selectedId,
  height,
  onSelect,
  onOpenFull,
  onResize,
  onClose,
}: Props) {
  const app = apps.find((item) => item.id === selectedId) ?? null;
  const appId = app?.id ?? null;
  const viewport = useRef<HTMLPreElement>(null);
  const [stream, setStream] = useState<LogStream>("stdout");
  const [follow, setFollow] = useState(true);
  const [wrap, setWrap] = useState(false);
  const [page, setPage] = useState<LogPage | null>(null);
  const [loaded, setLoaded] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [folderError, setFolderError] = useState<string | null>(null);
  const [run, setRun] = useState<string | null>(null);
  const filter = useLogFilter();
  const { applied } = filter;
  const search = useLogSearch(filter, page?.lines ?? NO_LINES, page?.patternError ?? null);

  useEffect(() => {
    setPage(null);
    setLoaded(false);
    setError(null);
    setFolderError(null);
    setRun(null);
  }, [appId, stream]);

  useEffect(() => {
    if (!appId) return;

    let active = true;
    let timer: ReturnType<typeof setTimeout>;
    const load = async () => {
      try {
        const runs = await logRuns(appId);
        if (!active) return;
        const latest = latestRun(runs);
        const next = latest ? await logPage(appId, latest, stream, null, null, applied) : null;
        if (!active) return;
        setRun(latest ?? null);
        setPage(next);
        setLoaded(true);
        setError(null);
      } catch (err) {
        if (active) {
          setLoaded(true);
          setError(toBackendError(err).message);
        }
      } finally {
        if (active && follow) {
          timer = setTimeout(() => void load(), 1000);
        }
      }
    };
    void load();
    return () => {
      active = false;
      clearTimeout(timer);
    };
  }, [appId, stream, follow, applied]);

  const openFolder = async (id: string) => {
    setFolderError(null);
    try {
      await openLogFolder(id, run);
    } catch (err) {
      setFolderError(toBackendError(err).message);
    }
  };

  const startResize = (event: ReactMouseEvent<HTMLDivElement>) => {
    event.preventDefault();
    const startY = event.clientY;
    const startHeight = height;
    const onMove = (moveEvent: MouseEvent) => {
      const max = Math.max(220, Math.floor(window.innerHeight * 0.65));
      const next = Math.min(max, Math.max(140, startHeight + (startY - moveEvent.clientY)));
      onResize(next);
    };
    const onUp = () => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
    };
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
  };

  return (
    <section
      className="preview-dock"
      aria-label="ログプレビュー"
      style={{ height: `${height}px` }}
    >
      <div
        className="dock-resizer"
        role="separator"
        aria-orientation="horizontal"
        aria-label="ログプレビューの高さを調整"
        tabIndex={0}
        onMouseDown={startResize}
        onKeyDown={(event) => {
          if (event.key === "ArrowUp") {
            event.preventDefault();
            onResize(Math.min(560, height + 24));
          } else if (event.key === "ArrowDown") {
            event.preventDefault();
            onResize(Math.max(140, height - 24));
          }
        }}
      />
      <div className="dock-header">
        <div className="dock-title-group">
          <span className="dock-title">ログプレビュー</span>
          {apps.length > 0 && (
            <select
              className="dock-select"
              aria-label="プレビュー対象アプリ"
              value={appId ?? ""}
              onChange={(event) => onSelect(event.target.value)}
            >
              {apps.map((item) => (
                <option key={item.id} value={item.id}>
                  {item.displayName ?? item.name} ({appState(item).label})
                </option>
              ))}
            </select>
          )}
          <div className="segmented" role="group" aria-label="プレビュー出力の種類">
            <button
              type="button"
              aria-pressed={stream === "stdout"}
              onClick={() => setStream("stdout")}
            >
              stdout
            </button>
            <button
              type="button"
              aria-pressed={stream === "stderr"}
              onClick={() => setStream("stderr")}
            >
              stderr
            </button>
          </div>
        </div>
        <div className="dock-actions">
          <LogSearchBar search={search} compact />
          <button
            type="button"
            className="btn-ghost"
            aria-pressed={follow}
            onClick={() => setFollow((value) => !value)}
          >
            {follow ? "● 自動追尾" : "自動追尾"}
          </button>
          <button
            type="button"
            className="btn-ghost"
            aria-pressed={wrap}
            onClick={() => setWrap((value) => !value)}
          >
            折り返し
          </button>
          {app && (
            <button type="button" className="btn-ghost" onClick={() => void openFolder(app.id)}>
              フォルダを開く
            </button>
          )}
          {app && (
            <button
              type="button"
              className="btn-ghost"
              onClick={() => onOpenFull(app)}
            >
              詳細ログ…
            </button>
          )}
          <button
            type="button"
            className="btn-ghost"
            aria-label="ログプレビューを閉じる"
            onClick={onClose}
          >
            ✕
          </button>
        </div>
      </div>
      <div className="dock-body">
        {error && <p className="dock-banner error" role="alert">{error}</p>}
        {folderError && <p className="dock-banner error" role="alert">{folderError}</p>}
        {isNarrowed(applied) && page && page.totalLines > 0 && (
          <p className="dock-banner info" role="status">
            最新の64KBだけを絞り込んでいます。ログ全体から探すには「詳細ログ…」を開いてください。
          </p>
        )}
        {page?.warning && <p className="dock-banner" role="status">{page.warning}</p>}
        {!app ? (
          <p className="dock-empty">
            登録したアプリを選択すると、最新のコンソールログをここにプレビュー表示します。
          </p>
        ) : page && page.totalLines > 0 ? (
          <LogConsole
            search={search}
            viewport={viewport}
            className={`console-output dock-console${wrap ? " wrap" : ""}`}
            follow={follow}
          />
        ) : !error ? (
          <p className="dock-empty">
            {loaded ? "この出力のログはありません。" : "読み込み中…"}
          </p>
        ) : null}
      </div>
    </section>
  );
}
