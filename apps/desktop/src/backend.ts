import { invoke } from "@tauri-apps/api/core";

export type DaemonInfo = { version: string; protocol: number; pid: number };

export type AppOverview = {
  id: string;
  name: string;
  state: "running" | "stopped" | "failed";
  pid: number | null;
  startedAt: string | null;
  exitCode: number | null;
  exitedAt: string | null;
  stopReason: "requested" | "forced" | "exited" | "unknown" | null;
  workingDirectory: string | null;
  ports: number[] | null;
  configError: string | null;
};

export type JavaProcess = {
  pid: number;
  name: string;
  command: string | null;
  startedAt: string | null;
  workingDirectory: string | null;
  ports: number[] | null;
};

export type Overview = {
  apps: AppOverview[];
  external: JavaProcess[];
  unreadableCount: number;
  appsFile: string;
  configError: string | null;
  trayErrors?: Record<string, BackendError>;
};

export type BackendError = { code: string; message: string };

/** 常駐プロセスに接続する。動いていなければ起動する。ほかの呼び出しは起動しない。 */
export const connectBackend = () => invoke<DaemonInfo>("connect_backend");
export const fetchOverview = () => invoke<Overview>("overview");
export const startApp = (id: string) => invoke("start_app", { id });
export const stopApp = (id: string, force: boolean) => invoke("stop_app", { id, force });
export const restartApp = (id: string) => invoke("restart_app", { id });
/** 起動時刻は、確認した相手と同じかの照合に使う。 */
export const stopExternal = (pid: number, startedAt: string) =>
  invoke("stop_external", { pid, startedAt });

/** Rust側のエラーは `{ code, message }` の形で届く。 */
export function toBackendError(error: unknown): BackendError {
  if (typeof error === "object" && error !== null && "message" in error) {
    const code = "code" in error ? String(error.code) : "unknown";
    return { code, message: String(error.message) };
  }
  return { code: "unknown", message: String(error) };
}
