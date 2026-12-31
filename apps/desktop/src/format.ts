import type { AppOverview } from "./backend";

const time = new Intl.DateTimeFormat("ja-JP", { hour: "2-digit", minute: "2-digit" });
const date = new Intl.DateTimeFormat("ja-JP", { month: "numeric", day: "numeric" });

export const UNKNOWN = "不明";

/** 今日なら「今日 21:08」、それ以外は「12/27 21:08」。 */
export function formatTime(iso: string | null): string {
  if (iso === null) return UNKNOWN;
  const value = new Date(iso);
  const isToday = value.toDateString() === new Date().toDateString();
  return `${isToday ? "今日" : date.format(value)} ${time.format(value)}`;
}

const STATES = {
  running: { label: "実行中" },
  stopped: { label: "停止" },
  failed: { label: "異常終了" },
  starting: { label: "起動中", note: "準備待ち" },
  ready: { label: "稼働中" },
  timedOut: { label: "準備未確認", note: "時間切れ" },
} as const;

/** 実行中なら、起動完了の確認結果まで含めた状態。`kind` は表示のクラス名に使う。 */
export function appState(app: AppOverview): { kind: keyof typeof STATES; label: string; note?: string } {
  const kind = (app.state === "running" && app.readiness) || app.state;
  return { kind, ...STATES[kind] };
}

export function formatPorts(ports: number[] | null): string {
  if (ports === null) return UNKNOWN;
  return ports.length > 0 ? ports.join(", ") : "-";
}

/** `-1` のような負の値で知られるコードに合わせる。 */
export function formatExitCode(code: number | null): string {
  return code === null ? UNKNOWN : String(code | 0);
}
