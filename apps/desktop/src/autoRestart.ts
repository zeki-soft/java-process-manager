import type { AutoRestart } from "./backend";
import { integer } from "./healthCheck";

/** 入力途中の値も持てるよう、数値も文字列で持つ。 */
export type RestartForm = { enabled: boolean; maxRetries: string; delay: string };

export function toRestartForm(policy: AutoRestart | null | undefined): RestartForm {
  return {
    enabled: policy != null,
    maxRetries: String(policy?.maxRetries ?? 3),
    delay: String(policy?.delaySeconds ?? 2),
  };
}

/** 入力に誤りがあれば、その説明を持つ `Error` を投げる。 */
export function toAutoRestart(form: RestartForm): AutoRestart | null {
  if (!form.enabled) return null;
  return {
    maxRetries: integer(form.maxRetries, 1, 20, "最大回数"),
    delaySeconds: integer(form.delay, 1, 300, "最初の待ち時間（秒）"),
  };
}
