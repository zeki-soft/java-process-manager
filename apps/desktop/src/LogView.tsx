import { Fragment, type RefObject, useEffect, useMemo, useState } from "react";
import type { LogFilter, LogLine } from "./backend";
import { type FormattedLog, formatLogLines } from "./logFormat";

const NO_FILTER: LogFilter = {
  query: "",
  caseSensitive: false,
  regex: false,
  matchesOnly: false,
  minLevel: null,
};
/** 入力の途中では調べない。 */
const TYPING_MS = 200;

const LEVELS = [
  [null, "すべて"],
  ["warn", "WARN以上"],
  ["error", "ERROR"],
] as const;

export const hasQuery = (filter: LogFilter) => filter.query.trim() !== "";
/** 出さない行がある条件か。 */
export const isNarrowed = (filter: LogFilter) =>
  filter.minLevel !== null || (filter.matchesOnly && hasQuery(filter));

export type LogFilterState = {
  /** 入力欄の内容。 */
  filter: LogFilter;
  /** 読み込みに使う条件。入力が落ち着いてから変わる。 */
  applied: LogFilter;
  update: (change: Partial<LogFilter>) => void;
};

export function useLogFilter(): LogFilterState {
  const [filter, setFilter] = useState(NO_FILTER);
  const [applied, setApplied] = useState(NO_FILTER);

  useEffect(() => {
    if (filter === applied) return;
    const timer = setTimeout(() => setApplied(filter), TYPING_MS);
    return () => clearTimeout(timer);
  }, [filter, applied]);

  const update = (change: Partial<LogFilter>) => {
    const next = { ...filter, ...change };
    setFilter(next);
    if (!change.query) setApplied(next);
  };
  return { filter, applied, update };
}

export type LogSearchState = LogFilterState & {
  activeMatch: number;
  formatted: FormattedLog;
  patternError: string | null;
  step: (delta: number) => void;
  clear: () => void;
};

export function useLogSearch(
  state: LogFilterState,
  lines: LogLine[],
  patternError: string | null,
): LogSearchState {
  const [activeMatch, setActiveMatch] = useState(0);
  const formatted = useMemo(() => formatLogLines(lines), [lines]);

  useEffect(() => setActiveMatch(0), [state.applied]);
  useEffect(() => {
    if (activeMatch >= formatted.totalMatches) setActiveMatch(0);
  }, [formatted.totalMatches, activeMatch]);

  const step = (delta: number) => {
    const total = formatted.totalMatches;
    if (total === 0) return;
    setActiveMatch((current) => (current + delta + total) % total);
  };
  const clear = () => state.update({ query: "", matchesOnly: false });

  return { ...state, activeMatch, formatted, patternError, step, clear };
}

export function LogSearchBar({
  search,
  compact = false,
}: {
  search: LogSearchState;
  compact?: boolean;
}) {
  const { filter, update } = search;
  const searching = hasQuery(filter);
  const total = search.formatted.totalMatches;

  return (
    <div className={`log-search-bar${compact ? " compact" : ""}`} role="search">
      <div className="segmented" role="group" aria-label="ログレベル">
        {LEVELS.map(([level, label]) => (
          <button
            key={label}
            type="button"
            aria-pressed={filter.minLevel === level}
            onClick={() => update({ minLevel: level })}
          >
            {label}
          </button>
        ))}
      </div>
      <input
        type="search"
        aria-label="ログを検索"
        placeholder="ログを検索…"
        aria-invalid={search.patternError !== null}
        value={filter.query}
        onChange={(event) => update({ query: event.target.value })}
        onKeyDown={(event) => {
          if (event.key === "Enter") {
            event.preventDefault();
            search.step(event.shiftKey ? -1 : 1);
          } else if (event.key === "Escape" && searching) {
            event.preventDefault();
            search.clear();
          }
        }}
      />
      <button
        type="button"
        className="btn-ghost search-option"
        aria-label="大文字と小文字を区別"
        title="大文字と小文字を区別"
        aria-pressed={filter.caseSensitive}
        onClick={() => update({ caseSensitive: !filter.caseSensitive })}
      >
        Aa
      </button>
      <button
        type="button"
        className="btn-ghost search-option"
        aria-label="正規表現"
        title="正規表現"
        aria-pressed={filter.regex}
        onClick={() => update({ regex: !filter.regex })}
      >
        .*
      </button>
      {searching && !search.patternError && (
        <span className="log-search-count" role="status">
          {total > 0 ? `${search.activeMatch + 1} / ${total} 件` : "0 件"}
        </span>
      )}
      <button
        type="button"
        className="btn-ghost"
        aria-label="前の候補"
        disabled={!searching || total === 0}
        onClick={() => search.step(-1)}
      >
        ↑
      </button>
      <button
        type="button"
        className="btn-ghost"
        aria-label="次の候補"
        disabled={!searching || total === 0}
        onClick={() => search.step(1)}
      >
        ↓
      </button>
      <button
        type="button"
        className="btn-ghost"
        aria-pressed={filter.matchesOnly}
        disabled={!searching}
        onClick={() => update({ matchesOnly: !filter.matchesOnly })}
      >
        一致行のみ
      </button>
      {searching && (
        <button
          type="button"
          className="btn-ghost"
          aria-label="検索をクリア"
          onClick={search.clear}
        >
          クリア
        </button>
      )}
      {search.patternError && (
        <span className="log-pattern-error" role="alert">{search.patternError}</span>
      )}
    </div>
  );
}

export function LogConsole({
  search,
  viewport,
  className,
  follow,
}: {
  search: LogSearchState;
  viewport: RefObject<HTMLPreElement | null>;
  className: string;
  follow: boolean;
}) {
  const searching = hasQuery(search.applied);
  const { lines } = search.formatted;

  useEffect(() => {
    if (!searching || search.formatted.totalMatches === 0) return;
    const node = viewport.current?.querySelector<HTMLElement>(
      `[data-match-index="${search.activeMatch}"]`,
    );
    node?.scrollIntoView?.({ block: "nearest" });
  }, [searching, search.activeMatch, search.formatted.totalMatches, viewport]);

  useEffect(() => {
    if (follow && !searching && viewport.current) {
      viewport.current.scrollTop = viewport.current.scrollHeight;
    }
  }, [follow, searching, search.formatted, viewport]);

  if (lines.length === 0) {
    return <p className={`${className} empty`}>条件に合う行はありません。</p>;
  }

  return (
    <pre className={className} ref={viewport} tabIndex={0}>
      {lines.map((line) => (
        <div key={line.lineNumber} className="log-line">
          {line.spans.length === 0
            ? "\n"
            : line.spans.map((span, idx) => {
                const levelClass = span.levelTone ? `log-lvl-${span.levelTone}` : undefined;
                if (span.matchIndex !== null) {
                  const isActive = span.matchIndex === search.activeMatch;
                  return (
                    <mark
                      key={idx}
                      className={`log-match${isActive ? " active" : ""}${levelClass ? ` ${levelClass}` : ""}`}
                      data-match-index={span.matchIndex}
                      style={span.style}
                    >
                      {span.text}
                    </mark>
                  );
                }
                if (levelClass || span.style) {
                  return (
                    <span key={idx} className={levelClass} style={span.style}>
                      {span.text}
                    </span>
                  );
                }
                return <Fragment key={idx}>{span.text}</Fragment>;
              })}
        </div>
      ))}
    </pre>
  );
}
