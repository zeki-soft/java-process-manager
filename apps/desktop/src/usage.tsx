import type { Overview } from "./backend";
import { formatCpu, formatMemory, formatTime, formatUptime } from "./format";

type Running = { pid: number | null; startedAt: string | null; cpuPercent: number | null };

/** 起動直後の一時的な負荷を数えないよう、続いた時間で判断する。 */
const HIGH_LOAD_MS = 10_000;
/** 更新がこれより途切れたら、続いていたとはみなさない。 */
const MAX_GAP_MS = 10_000;
/** 1スレッドを使い切っていても、測定の誤差で少し低く出る。 */
const ONE_THREAD_RATIO = 0.9;

/** PIDは使い回されるので、起動時刻と組にする。 */
const loadKey = ({ pid, startedAt }: Running) => `${pid} ${startedAt}`;

/** 1スレッド分以上のCPUを使い始めた時刻。 */
export type LoadHistory = { at: number; since: ReadonlyMap<string, number> };

export const NO_LOAD: LoadHistory = { at: 0, since: new Map() };

export function trackLoad(last: LoadHistory, overview: Overview, now: number): LoadHistory {
  const threshold = (100 / overview.logicalProcessors) * ONE_THREAD_RATIO;
  const previous = now - last.at < MAX_GAP_MS ? last.since : NO_LOAD.since;
  const since = new Map<string, number>();
  for (const process of [...overview.apps, ...overview.external]) {
    if (process.cpuPercent === null || process.cpuPercent < threshold) continue;
    const key = loadKey(process);
    since.set(key, previous.get(key) ?? now);
  }
  return { at: now, since };
}

export function isHighLoad(history: LoadHistory, process: Running): boolean {
  const since = history.since.get(loadKey(process));
  return since !== undefined && history.at - since >= HIGH_LOAD_MS;
}

type UsageProps = { cpuPercent: number | null; memoryBytes: number | null; high: boolean };

export function UsageCell({ cpuPercent, memoryBytes, high }: UsageProps) {
  return (
    <td className="number mono">
      <span className={high ? "cpu high" : "cpu"}>{formatCpu(cpuPercent)}</span>
      {high && (
        <span className="high-load" title="1スレッド分以上のCPUを10秒以上使い続けています">高負荷</span>
      )}
      <small className="sub-line">{formatMemory(memoryBytes)}</small>
    </td>
  );
}

export function StartedCell({ startedAt, uptimeSeconds }: { startedAt: string | null; uptimeSeconds: number | null }) {
  return (
    <td className="number mono">
      {formatTime(startedAt)}
      {uptimeSeconds !== null && (
        <small className="sub-line" title="稼働時間">{formatUptime(uptimeSeconds)}</small>
      )}
    </td>
  );
}
