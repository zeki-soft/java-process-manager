import type { CSSProperties } from "react";
import type { LogLine } from "./backend";

export type AnsiStyle = {
  color?: string;
  backgroundColor?: string;
  bold?: boolean;
  dim?: boolean;
  italic?: boolean;
  underline?: boolean;
};

export type LevelTone = "error" | "warn" | "info" | "debug";

export type StyledSpan = {
  text: string;
  style?: CSSProperties;
  levelTone?: LevelTone;
  matchIndex: number | null;
};

export type ParsedLogLine = {
  lineNumber: number;
  plainText: string;
  spans: StyledSpan[];
};

export type FormattedLog = {
  lines: ParsedLogLine[];
  totalMatches: number;
};

const ANSI_STANDARD = [
  "#6e7681", // black (lifted for dark console legibility)
  "#f47067", // red
  "#57ab5a", // green
  "#e0af68", // yellow
  "#539bf5", // blue
  "#b083f0", // magenta
  "#56d4dd", // cyan
  "#cdd9e5", // white
];

const ANSI_BRIGHT = [
  "#8b949e", // bright black / gray
  "#ff938a", // bright red
  "#6bc46d", // bright green
  "#f2cc60", // bright yellow
  "#79c0ff", // bright blue
  "#d2a8ff", // bright magenta
  "#76e3ea", // bright cyan
  "#f0f6fc", // bright white
];

// OSC / CSI / 2-byte ESC シーケンスにマッチする正規表現。
// SGR は ESC [ <params> m の形式で、それ以外の制御シーケンスは除去する。
// 一致箇所の位置がずれないよう、Rust側の `logs/search.rs` と同じ規則にする。
const ANSI_TOKEN_RE =
  // eslint-disable-next-line no-control-regex
  /\x1b(?:\][^\x07\x1b]*(?:\x07|\x1b\\)|\[([0-9;?]*)([A-Za-z])|[@-Z\\-_])/g;

// 日本語のWindowsでは、Java標準のロガーが行頭に「重大: 」のように書く。
const LEVEL_TOKEN_RE = /\b(?:FATAL|ERROR|SEVERE|WARNING|WARN|INFO|DEBUG|TRACE)\b|^(?:重大|警告|情報)(?=: )/g;

function color256(code: number): string | undefined {
  if (!Number.isInteger(code) || code < 0 || code > 255) return undefined;
  if (code < 8) return ANSI_STANDARD[code];
  if (code < 16) return ANSI_BRIGHT[code - 8];
  if (code < 232) {
    const idx = code - 16;
    const r = Math.floor(idx / 36);
    const g = Math.floor((idx % 36) / 6);
    const b = idx % 6;
    const ch = (v: number) => (v === 0 ? 0 : 55 + v * 40);
    return `rgb(${ch(r)}, ${ch(g)}, ${ch(b)})`;
  }
  const gray = 8 + (code - 232) * 10;
  return `rgb(${gray}, ${gray}, ${gray})`;
}

function clampByte(n: number): number {
  if (!Number.isFinite(n)) return 0;
  return Math.max(0, Math.min(255, Math.trunc(n)));
}

function applySgr(current: AnsiStyle, rawParams: string): AnsiStyle {
  const next: AnsiStyle = { ...current };
  const codes = rawParams === "" ? [0] : rawParams.split(";").map((part) => (part === "" ? 0 : Number(part)));

  for (let i = 0; i < codes.length; i++) {
    const code = codes[i];
    if (!Number.isFinite(code)) continue;
    if (code === 0) {
      delete next.color;
      delete next.backgroundColor;
      delete next.bold;
      delete next.dim;
      delete next.italic;
      delete next.underline;
    } else if (code === 1) {
      next.bold = true;
    } else if (code === 2) {
      next.dim = true;
    } else if (code === 3) {
      next.italic = true;
    } else if (code === 4) {
      next.underline = true;
    } else if (code === 22) {
      delete next.bold;
      delete next.dim;
    } else if (code === 23) {
      delete next.italic;
    } else if (code === 24) {
      delete next.underline;
    } else if (code >= 30 && code <= 37) {
      next.color = ANSI_STANDARD[code - 30];
    } else if (code === 39) {
      delete next.color;
    } else if (code >= 40 && code <= 47) {
      next.backgroundColor = ANSI_STANDARD[code - 40];
    } else if (code === 49) {
      delete next.backgroundColor;
    } else if (code >= 90 && code <= 97) {
      next.color = ANSI_BRIGHT[code - 90];
    } else if (code >= 100 && code <= 107) {
      next.backgroundColor = ANSI_BRIGHT[code - 100];
    } else if (code === 38 || code === 48) {
      const isFg = code === 38;
      const mode = codes[i + 1];
      if (mode === 5 && i + 2 < codes.length) {
        const resolved = color256(codes[i + 2]);
        if (resolved) {
          if (isFg) next.color = resolved;
          else next.backgroundColor = resolved;
        }
        i += 2;
      } else if (mode === 2 && i + 4 < codes.length) {
        const resolved = `rgb(${clampByte(codes[i + 2])}, ${clampByte(codes[i + 3])}, ${clampByte(codes[i + 4])})`;
        if (isFg) next.color = resolved;
        else next.backgroundColor = resolved;
        i += 4;
      }
    }
  }
  return next;
}

function toCss(style: AnsiStyle): CSSProperties | undefined {
  const css: CSSProperties = {};
  let hasAny = false;
  if (style.color) {
    css.color = style.color;
    hasAny = true;
  }
  if (style.backgroundColor) {
    css.backgroundColor = style.backgroundColor;
    hasAny = true;
  }
  if (style.bold) {
    css.fontWeight = 700;
    hasAny = true;
  }
  if (style.dim) {
    css.opacity = 0.72;
    hasAny = true;
  }
  if (style.italic) {
    css.fontStyle = "italic";
    hasAny = true;
  }
  if (style.underline) {
    css.textDecoration = "underline";
    hasAny = true;
  }
  return hasAny ? css : undefined;
}

function levelToneFor(token: string): LevelTone {
  switch (token) {
    case "FATAL":
    case "ERROR":
    case "SEVERE":
    case "重大":
      return "error";
    case "WARN":
    case "WARNING":
    case "警告":
      return "warn";
    case "INFO":
    case "情報":
      return "info";
    default:
      return "debug";
  }
}

type RawSpan = {
  text: string;
  style?: CSSProperties;
  levelTone?: LevelTone;
};

function parseLineAnsi(rawLine: string, activeStyle: AnsiStyle): {
  spans: RawSpan[];
  plainText: string;
  hasAnsiColor: boolean;
  nextStyle: AnsiStyle;
} {
  let style = activeStyle;
  let hasAnsiColor = Boolean(activeStyle.color || activeStyle.backgroundColor);
  const spans: RawSpan[] = [];
  let plainText = "";
  let cursor = 0;

  ANSI_TOKEN_RE.lastIndex = 0;
  let match: RegExpExecArray | null;
  while ((match = ANSI_TOKEN_RE.exec(rawLine)) !== null) {
    if (match.index > cursor) {
      const chunk = rawLine.slice(cursor, match.index);
      plainText += chunk;
      spans.push({ text: chunk, style: toCss(style) });
    }
    const params = match[1];
    const finalByte = match[2];
    if (finalByte === "m" && params !== undefined && !params.includes("?")) {
      style = applySgr(style, params);
      if (style.color || style.backgroundColor) hasAnsiColor = true;
    }
    cursor = match.index + match[0].length;
  }

  if (cursor < rawLine.length) {
    const tail = rawLine.slice(cursor);
    plainText += tail;
    spans.push({ text: tail, style: toCss(style) });
  }

  return { spans, plainText, hasAnsiColor, nextStyle: style };
}

function highlightLogLevels(plainText: string, existing: RawSpan[]): RawSpan[] {
  const result: RawSpan[] = [];
  for (const span of existing) {
    if (span.style?.color || span.style?.backgroundColor) {
      result.push(span);
      continue;
    }
    LEVEL_TOKEN_RE.lastIndex = 0;
    let cursor = 0;
    let match: RegExpExecArray | null;
    while ((match = LEVEL_TOKEN_RE.exec(span.text)) !== null) {
      if (match.index > cursor) {
        result.push({ text: span.text.slice(cursor, match.index), style: span.style });
      }
      result.push({
        text: match[0],
        style: span.style,
        levelTone: levelToneFor(match[0]),
      });
      cursor = match.index + match[0].length;
    }
    if (cursor < span.text.length) {
      result.push({ text: span.text.slice(cursor), style: span.style });
    }
  }
  if (result.length === 0 && plainText.length === 0) {
    return [];
  }
  return result;
}

function overlayMatches(
  spans: RawSpan[],
  ranges: Array<[number, number]>,
  startMatchIndex: number,
): StyledSpan[] {
  if (ranges.length === 0) {
    return spans.map((span) => ({ ...span, matchIndex: null }));
  }
  const output: StyledSpan[] = [];
  let offset = 0;
  let rangeIdx = 0;

  for (const span of spans) {
    const spanEnd = offset + span.text.length;
    let localPos = 0;

    while (rangeIdx < ranges.length && ranges[rangeIdx][1] <= offset) {
      rangeIdx++;
    }

    let r = rangeIdx;
    while (r < ranges.length && ranges[r][0] < spanEnd) {
      const [mStart, mEnd] = ranges[r];
      const segStart = Math.max(offset + localPos, mStart);
      const segEnd = Math.min(spanEnd, mEnd);

      if (segStart > offset + localPos) {
        output.push({
          text: span.text.slice(localPos, segStart - offset),
          style: span.style,
          levelTone: span.levelTone,
          matchIndex: null,
        });
      }
      if (segEnd > segStart) {
        output.push({
          text: span.text.slice(segStart - offset, segEnd - offset),
          style: span.style,
          levelTone: span.levelTone,
          matchIndex: startMatchIndex + r,
        });
      }
      localPos = segEnd - offset;
      if (mEnd <= spanEnd) {
        r++;
      } else {
        break;
      }
    }

    if (localPos < span.text.length) {
      output.push({
        text: span.text.slice(localPos),
        style: span.style,
        levelTone: span.levelTone,
        matchIndex: null,
      });
    }
    offset = spanEnd;
  }

  return output;
}

/**
 * ログの行を、ANSIカラー・ログレベルの色分け・一致箇所の強調付きで構造化する。
 * 一致箇所は、ANSIコードを除いた文字列での位置で受け取る。
 */
export function formatLogLines(source: LogLine[]): FormattedLog {
  let style: AnsiStyle = {};
  let totalMatches = 0;
  const lines = source.map(({ text, matches }, index): ParsedLogLine => {
    const parsed = parseLineAnsi(text, style);
    style = parsed.nextStyle;
    const colored = parsed.hasAnsiColor
      ? parsed.spans
      : highlightLogLevels(parsed.plainText, parsed.spans);
    const spans = overlayMatches(colored, matches, totalMatches);
    totalMatches += matches.length;
    return { lineNumber: index + 1, plainText: parsed.plainText, spans };
  });
  return { lines, totalMatches };
}
