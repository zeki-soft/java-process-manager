import type { Build, LogRun } from "./backend";
import { integer } from "./healthCheck";

/** 起動履歴の中で、最新のビルドの出力を表すID。 */
export const BUILD_RUN = "build";

export const latestRun = (runs: LogRun[] | null) => runs?.find((run) => run.id !== BUILD_RUN)?.id;

/** 入力途中の値も持てるよう、数値も文字列で持つ。 */
export type BuildForm = { command: string; timeout: string; workingDirectory: string };

export function toBuildForm(build: Build | null | undefined): BuildForm {
  return {
    command: build?.command ?? "",
    timeout: String(build?.timeoutSeconds ?? 600),
    workingDirectory: build?.workingDirectory ?? "",
  };
}

/** コマンドが空なら設定しない。入力に誤りがあれば、その説明を持つ `Error` を投げる。 */
export function toBuild(form: BuildForm): Build | null {
  const command = form.command.trim();
  if (command === "") return null;
  return {
    command,
    timeoutSeconds: integer(form.timeout, 1, 3600, "ビルドの制限時間（秒）"),
    workingDirectory: form.workingDirectory.trim() || null,
  };
}
