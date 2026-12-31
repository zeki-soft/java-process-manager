import { invoke } from "@tauri-apps/api/core";

export type DaemonInfo = { version: string; protocol: number; pid: number };

export type GitConfig = {
  repository: string | null;
  worktreePath: string | null;
  branch: string | null;
};

export type GitInfo = {
  repository: string;
  repositoryPath?: string | null;
  worktreePath: string;
  branch?: string | null;
  commit?: string | null;
  linkedWorktree?: boolean;
  missing?: boolean;
};

export type GitInspection = {
  current: GitInfo | null;
  worktrees: GitInfo[];
};

export function gitLabel(git: GitInfo): string {
  const head = git.branch || git.commit || "HEAD";
  return `${git.repository} @ ${head}`;
}

/** ブラウザで開くURL。`/` で始まるパスか、このPCのURL。 */
export type OpenUrl = { name?: string | null; url: string };

export type AutoRestartStatus = {
  attempt: number;
  maxRetries: number;
  /** 次に起動する時刻。待っている間だけ入る。 */
  nextRetryAt: string | null;
  exhausted: boolean;
  lastError?: string;
};

export type AppOverview = {
  id: string;
  name: string;
  displayName?: string | null;
  registered?: boolean;
  group?: string;
  state: "running" | "stopped" | "failed";
  /** 起動完了の確認結果。確認方法の設定がないか、動いていなければない。 */
  readiness?: "starting" | "ready" | "timedOut";
  pid: number | null;
  startedAt: string | null;
  /** 起動からの秒数。 */
  uptimeSeconds: number | null;
  /** PC全体を100%としたCPU使用率。 */
  cpuPercent: number | null;
  /** 使っている物理メモリ。 */
  memoryBytes: number | null;
  exitCode: number | null;
  exitedAt: string | null;
  stopReason: "requested" | "forced" | "exited" | "unknown" | null;
  /** 自動再起動の進み具合。関わっていなければない。 */
  autoRestart?: AutoRestartStatus;
  /** ビルドを始めた時刻。ビルドしている間だけ入る。 */
  buildingSince?: string;
  workingDirectory: string | null;
  git?: GitInfo | null;
  orphanedWorktree?: boolean;
  ports: number[] | null;
  configuredPorts?: number[];
  portWarnings?: string[];
  configError: string | null;
  /** ビルドしてから起動できるか。`configError` もあれば、jarやクラスがまだないことを示す。 */
  canBuild?: boolean;
  openUrls?: OpenUrl[];
};

export type JavaProcess = {
  pid: number;
  name: string;
  displayName?: string | null;
  command: string | null;
  startedAt: string | null;
  /** 起動からの秒数。 */
  uptimeSeconds: number | null;
  /** PC全体を100%としたCPU使用率。 */
  cpuPercent: number | null;
  /** 使っている物理メモリ。 */
  memoryBytes: number | null;
  workingDirectory: string | null;
  ports: number[] | null;
  git?: GitInfo | null;
  workingDirectoryMissing?: boolean;
};

export type Overview = {
  apps: AppOverview[];
  external: JavaProcess[];
  unreadableCount: number;
  /** PCのスレッド数。 */
  logicalProcessors: number;
  appsFile: string;
  configError: string | null;
  trayErrors?: Record<string, BackendError>;
};

export type BackendError = { code: string; message: string };

export type BatchOperation = "start" | "stop" | "restart";

export type BatchResult = {
  operation: BatchOperation;
  group: string | null;
  succeeded: number;
  skipped: number;
  failed: number;
  results: {
    id: string;
    name: string;
    outcome: "succeeded" | "skipped" | "failed";
    error?: BackendError;
  }[];
};

export type UpdateCheckResult =
  | {
      status: "available";
      currentVersion: string;
      version: string;
      date: string | null;
      body: string | null;
    }
  | { status: "upToDate"; currentVersion: string }
  | { status: "unconfigured"; currentVersion: string; reason: string };

export type HealthCheck =
  | { type: "http"; url: string; expectedStatus: number; timeoutSeconds: number }
  | { type: "tcp"; port: number; timeoutSeconds: number };

export type AutoRestart = { maxRetries: number; delaySeconds: number };

export type Build = { command: string; timeoutSeconds: number; workingDirectory?: string | null };

export type AppSettings = {
  id: string;
  name: string | null;
  group?: string | null;
  jdk: string | null;
  jar: string | null;
  classpath: string[];
  mainClass: string | null;
  jvmOptions: string[];
  args: string[];
  workingDirectory: string;
  env: Record<string, string>;
  logRetentionDays: number | null;
  ports?: number[];
  git?: GitConfig | null;
  healthCheck?: HealthCheck | null;
  autoRestart?: AutoRestart | null;
  build?: Build | null;
  openUrls?: OpenUrl[];
};

export type SettingsView = {
  revision: string;
  config: AppSettings | null;
  protectedEnv: string[];
  configError: string | null;
};

export type SettingsChange = {
  revision: string;
  originalId: string | null;
  config: AppSettings;
  protectedEnv: Record<string, string | null>;
  acceptPortWarnings: boolean;
};

export type InstalledJdk = {
  path: string;
  version: string | null;
  jre: boolean;
  javaHome: boolean;
};
/** 外部起動のJavaから読んだ、登録の初期値。秘密らしい値は `***` に伏せてある。 */
export type Imported = {
  jdk: string | null;
  workingDirectory: string | null;
  jar: string | null;
  classpath: string[];
  mainClass: string | null;
  jvmOptions: string[];
  args: string[];
  ports: number[];
  /** 値を伏せた引数。 */
  masked: string[];
  /** IDEやデバッガーのためのもので、除いた引数。 */
  removed: string[];
  /** 実在しないので除いた、クラスパスの項目。 */
  missingClasspath: string[];
  /** 中身を取り込めない引数ファイル。 */
  argumentFiles: string[];
  /** 登録では使えない、モジュールでの起動。 */
  module: string | null;
};
export type SettingsPath = "jdk" | "jar" | "workingDirectory" | "worktreePath" | "buildDirectory";

export type LogStream = "stdout" | "stderr";
export type LogRun = { id: string; startedAt: string | null };
export type LogFilter = {
  query: string;
  caseSensitive: boolean;
  regex: boolean;
  /** `query` に一致する行だけを残す。 */
  matchesOnly: boolean;
  /** このレベル以上の行だけを残す。 */
  minLevel: "warn" | "error" | null;
};
/** `matches` は、色のコードを除いた文字列での位置。 */
export type LogLine = { text: string; matches: [number, number][] };
export type LogLines = {
  lines: LogLine[];
  /** 絞り込む前の行数。 */
  totalLines: number;
  patternError: string | null;
  warning: string | null;
};
/** 起動のログ全体から探した結果。 */
export type LogSearchResult = LogLines & {
  /** 条件に合う行の総数。`lines` に入りきらないことがある。 */
  matchedLines: number;
  revision: string;
};
export type LogPage = LogLines & {
  segments: { part: number | null; bytes: number }[];
  start: number;
  end: number;
  size: number;
};

/** 常駐プロセスに接続する。動いていなければ起動する。ほかの呼び出しは起動しない。 */
export const connectBackend = () => invoke<DaemonInfo>("connect_backend");
/** 画面を閉じているか最小化している間は `null`。 */
export const fetchOverview = () => invoke<Overview | null>("overview");
export type LaunchOptions = { allowPortConflict?: boolean; build?: boolean };
export const startApp = (id: string, options: LaunchOptions = {}) => invoke("start_app", { id, ...options });
export const stopApp = (id: string, force: boolean) => invoke("stop_app", { id, force });
export const restartApp = (id: string, options: LaunchOptions = {}) => invoke("restart_app", { id, ...options });
/** グループまたは全体（`null`）のアプリをまとめて操作する。 */
export const batchApps = (operation: BatchOperation, group: string | null) =>
  invoke<BatchResult>("batch_apps", { operation, group });
export const inspectGit = (path: string) => invoke<GitInspection>("inspect_git", { path });
export const appSettings = (id: string | null) => invoke<SettingsView>("app_settings", { id });
export const saveAppSettings = (draft: SettingsChange) =>
  invoke<{ saved: boolean; warnings: string[] }>("save_app_settings", { draft });
export const deleteAppSettings = (id: string, revision: string) =>
  invoke<{ deleted: boolean }>("delete_app_settings", { id, revision });
export const installedJdks = () => invoke<InstalledJdk[]>("installed_jdks");
export const pickAppPath = (field: SettingsPath) => invoke<string | null>("pick_app_path", { field });
export const logRuns = (id: string) => invoke<LogRun[]>("log_runs", { id });
export const logPage = (id: string, run: string, stream: LogStream, part: number | null, end: number | null, filter: LogFilter) =>
  invoke<LogPage>("log_page", { id, run, stream, part, end, filter });
/** `known` は前回の `revision`。ログが増えていなければ `null` を返す。 */
export const searchLog = (id: string, run: string, stream: LogStream, filter: LogFilter, known: string | null) =>
  invoke<LogSearchResult | null>("search_log", { id, run, stream, filter, known });
/** `run` がなければ、アプリのログ全体の置き場所を開く。 */
export const openLogFolder = (id: string, run: string | null) => invoke("open_log_folder", { id, run });
export const saveLogText = (text: string) => invoke<boolean>("save_log_text", { text });
/** MCPの設定に書く、`java-manager.exe` の場所。 */
export const mcpServerPath = () => invoke<string>("mcp_server_path");
/** 既定のブラウザで開く。このPCのURLだけを開ける。 */
export const openUrl = (url: string) => invoke("open_url", { url });
/** 起動時刻は、確認した相手と同じかの照合に使う。 */
export const stopExternal = (pid: number, startedAt: string) =>
  invoke("stop_external", { pid, startedAt });
export const importProcess = (pid: number, startedAt: string) =>
  invoke<Imported>("import_process", { pid, startedAt });
/** 実行中のJavaに名前を付ける。`null` なら外す。 */
export const setProcessName = (pid: number, name: string | null) => invoke("set_process_name", { pid, name });
export const fetchAutostart = () => invoke<boolean>("autostart_status");
export const setAutostart = (enabled: boolean) => invoke<boolean>("set_autostart", { enabled });
export const checkUpdate = () => invoke<UpdateCheckResult>("check_update");
export const installUpdate = () => invoke<void>("install_update");

/** Rust側のエラーは `{ code, message }` の形で届く。 */
export function toBackendError(error: unknown): BackendError {
  if (typeof error === "object" && error !== null && "message" in error) {
    const code = "code" in error ? String(error.code) : "unknown";
    return { code, message: String(error.message) };
  }
  return { code: "unknown", message: String(error) };
}
