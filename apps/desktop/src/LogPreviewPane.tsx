import { type MouseEvent as ReactMouseEvent, useEffect, useRef, useState } from "react";
import { type AppOverview, type LogPage, type LogStream, logPage, logRuns, toBackendError } from "./backend";
import { LogConsole, LogSearchBar, useLogSearch } from "./LogView";

type Props = {
  apps: AppOverview[];
  selectedId: string | null;
  height: number;
  onSelect: (id: string) => void;
  onOpenFull: (app: AppOverview) => void;
  onResize: (height: number) => void;
  onClose: () => void;
};

const STATE_DOT = {
  running: "実行中",
  stopped: "停止",
  failed: "異常終了",
} as const;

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
  const search = useLogSearch(page?.text ?? "");

  useEffect(() => {
    setPage(null);
    setLoaded(false);
    setError(null);
    if (!appId) return;

    let active = true;
    let timer: ReturnType<typeof setTimeout>;
    const load = async () => {
      try {
        const runs = await logRuns(appId);
        if (!active) return;
        const latest = runs[0]?.id;
        const next = latest ? await logPage(appId, latest, stream, null, null) : null;
        if (!active) return;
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
  }, [appId, stream, follow]);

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
                  {item.displayName ?? item.name} ({STATE_DOT[item.state]})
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
        {page?.warning && <p className="dock-banner" role="status">{page.warning}</p>}
        {!app ? (
          <p className="dock-empty">
            登録したアプリを選択すると、最新のコンソールログをここにプレビュー表示します。
          </p>
        ) : page?.text ? (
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
