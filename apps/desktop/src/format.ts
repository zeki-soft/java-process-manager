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

/** 数秒後の予定にも使えるよう、秒まで示す。 */
export function formatClock(iso: string): string {
  return new Date(iso).toLocaleTimeString("ja-JP");
}

const STATES = {
  running: { label: "実行中" },
  stopped: { label: "停止" },
  failed: { label: "異常終了" },
  waiting: { label: "再起動待ち" },
  building: { label: "ビルド中" },
  unbuilt: { label: "未ビルド" },
  starting: { label: "起動中", note: "準備待ち" },
  ready: { label: "稼働中" },
  timedOut: { label: "準備未確認", note: "時間切れ" },
} as const;

/** jarやクラスがまだないだけで、ビルドすれば起動できる。 */
export const isUnbuilt = (app: AppOverview) => app.canBuild === true && app.configError !== null;

/** 起動完了の確認結果や、自動再起動の予定まで含めた状態。`kind` は表示のクラス名に使う。 */
export function appState(app: AppOverview): { kind: keyof typeof STATES; label: string; note?: string } {
  if (app.buildingSince) {
    return { kind: "building", ...STATES.building, note: `${formatClock(app.buildingSince)}から` };
  }
  const kind = app.state === "running" ? (app.readiness ?? "running")
    : app.autoRestart?.nextRetryAt ? "waiting"
      : app.state === "stopped" && isUnbuilt(app) ? "unbuilt" : app.state;
  return { kind, ...STATES[kind] };
}

export function restartNote(app: AppOverview): string | null {
  if (!app.autoRestart) return null;
  const { attempt, maxRetries, nextRetryAt, exhausted } = app.autoRestart;
  if (exhausted) return `自動再起動に${attempt}回失敗`;
  return `${nextRetryAt ? "" : "自動再起動 "}${attempt}/${maxRetries}回目`;
}

export function formatPorts(ports: number[] | null): string {
  if (ports === null) return UNKNOWN;
  return ports.length > 0 ? ports.join(", ") : "-";
}

export function formatCpu(percent: number | null): string {
  return percent === null ? UNKNOWN : `${percent.toFixed(1)}%`;
}

export function formatMemory(bytes: number | null): string {
  if (bytes === null) return UNKNOWN;
  const mb = Math.round(bytes / 1024 ** 2);
  return mb < 1024 ? `${mb} MB` : `${(bytes / 1024 ** 3).toFixed(1)} GB`;
}

/** 大きいほうから2つの単位で示す。 */
export function formatUptime(seconds: number): string {
  const minutes = Math.floor(seconds / 60);
  const hours = Math.floor(minutes / 60);
  const days = Math.floor(hours / 24);
  if (days > 0) return `${days}日${hours % 24}時間`;
  if (hours > 0) return `${hours}時間${minutes % 60}分`;
  return minutes > 0 ? `${minutes}分` : `${seconds}秒`;
}

/** `-1` のような負の値で知られるコードに合わせる。 */
export function formatExitCode(code: number | null): string {
  return code === null ? UNKNOWN : String(code | 0);
}
