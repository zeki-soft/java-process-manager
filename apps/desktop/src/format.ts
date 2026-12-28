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

export function formatPorts(ports: number[] | null): string {
  if (ports === null) return UNKNOWN;
  return ports.length > 0 ? ports.join(", ") : "-";
}

/** `-1` のような負の値で知られるコードに合わせる。 */
export function formatExitCode(code: number | null): string {
  return code === null ? UNKNOWN : String(code | 0);
}
