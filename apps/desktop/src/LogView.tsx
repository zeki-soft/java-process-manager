import { Fragment, type RefObject, useEffect, useMemo, useState } from "react";
import { type FormattedLog, formatLogText } from "./logFormat";

export type LogSearchState = {
  query: string;
  setQuery: (value: string) => void;
  filterMatches: boolean;
  setFilterMatches: (value: boolean) => void;
  activeMatch: number;
  formatted: FormattedLog;
  step: (delta: number) => void;
  clear: () => void;
};

export function useLogSearch(text: string): LogSearchState {
  const [query, setQueryState] = useState("");
  const [filterMatches, setFilterMatches] = useState(false);
  const [activeMatch, setActiveMatch] = useState(0);

  const formatted = useMemo(() => formatLogText(text, query), [text, query]);

  useEffect(() => {
    if (formatted.totalMatches === 0) {
      setActiveMatch(0);
    } else if (activeMatch >= formatted.totalMatches) {
      setActiveMatch(0);
    }
  }, [formatted.totalMatches, activeMatch]);

  const setQuery = (value: string) => {
    setQueryState(value);
    setActiveMatch(0);
  };

  const step = (delta: number) => {
    const total = formatted.totalMatches;
    if (total === 0) return;
    setActiveMatch((current) => (current + delta + total) % total);
  };

  const clear = () => {
    setQueryState("");
    setFilterMatches(false);
    setActiveMatch(0);
  };

  return {
    query,
    setQuery,
    filterMatches,
    setFilterMatches,
    activeMatch,
    formatted,
    step,
    clear,
  };
}

export function LogSearchBar({
  search,
  compact = false,
}: {
  search: LogSearchState;
  compact?: boolean;
}) {
  const hasQuery = search.query.trim().length > 0;
  const total = search.formatted.totalMatches;

  return (
    <div className={`log-search-bar${compact ? " compact" : ""}`} role="search">
      <input
        type="search"
        aria-label="ログを検索"
        placeholder="ログを検索…"
        value={search.query}
        onChange={(event) => search.setQuery(event.target.value)}
        onKeyDown={(event) => {
          if (event.key === "Enter") {
            event.preventDefault();
            search.step(event.shiftKey ? -1 : 1);
          } else if (event.key === "Escape" && hasQuery) {
            event.preventDefault();
            search.clear();
          }
        }}
      />
      {hasQuery && (
        <span className="log-search-count" role="status">
          {total > 0 ? `${search.activeMatch + 1} / ${total} 件` : "0 件"}
        </span>
      )}
      <button
        type="button"
        className="btn-ghost"
        aria-label="前の候補"
        disabled={!hasQuery || total === 0}
        onClick={() => search.step(-1)}
      >
        ↑
      </button>
      <button
        type="button"
        className="btn-ghost"
        aria-label="次の候補"
        disabled={!hasQuery || total === 0}
        onClick={() => search.step(1)}
      >
        ↓
      </button>
      <button
        type="button"
        className="btn-ghost"
        aria-pressed={search.filterMatches}
        disabled={!hasQuery}
        onClick={() => search.setFilterMatches(!search.filterMatches)}
      >
        一致行のみ
      </button>
      {hasQuery && (
        <button
          type="button"
          className="btn-ghost"
          aria-label="検索をクリア"
          onClick={search.clear}
        >
          クリア
        </button>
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
  const hasQuery = search.query.trim().length > 0;
  const visibleLines =
    hasQuery && search.filterMatches
      ? search.formatted.lines.filter((line) => line.hasMatch)
      : search.formatted.lines;

  useEffect(() => {
    if (!hasQuery || search.formatted.totalMatches === 0) return;
    const node = viewport.current?.querySelector<HTMLElement>(
      `[data-match-index="${search.activeMatch}"]`,
    );
    node?.scrollIntoView?.({ block: "nearest" });
  }, [hasQuery, search.activeMatch, search.formatted.totalMatches, viewport]);

  useEffect(() => {
    if (follow && !hasQuery && viewport.current) {
      viewport.current.scrollTop = viewport.current.scrollHeight;
    }
  }, [follow, hasQuery, search.formatted, viewport]);

  if (hasQuery && search.filterMatches && visibleLines.length === 0) {
    return (
      <p className={`${className} empty`}>
        「{search.query.trim()}」に一致する行はありません。
      </p>
    );
  }

  return (
    <pre className={className} ref={viewport} tabIndex={0}>
      {visibleLines.map((line) => (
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
