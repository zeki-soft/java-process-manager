import { invoke } from "@tauri-apps/api/core";

export type DaemonInfo = { version: string; protocol: number; pid: number };

/** 常駐プロセスに接続する。動いていなければ起動する。 */
export const connectBackend = () => invoke<DaemonInfo>("connect_backend");

/** 接続を確認する。動いていなくても起動しない。 */
export const backendStatus = () => invoke<DaemonInfo>("backend_status");

/** Rust側のエラーは `{ code, message }` の形で届く。 */
export function errorMessage(error: unknown): string {
  if (typeof error === "object" && error !== null && "message" in error) {
    return String(error.message);
  }
  return String(error);
}
