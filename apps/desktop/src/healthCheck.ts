import type { HealthCheck } from "./backend";

/** 入力途中の値も持てるよう、数値も文字列で持つ。 */
export type HealthForm = {
  type: "none" | HealthCheck["type"];
  url: string;
  status: string;
  port: string;
  timeout: string;
};

export function toHealthForm(check: HealthCheck | null | undefined): HealthForm {
  return {
    type: check?.type ?? "none",
    url: check?.type === "http" ? check.url : "",
    status: String(check?.type === "http" ? check.expectedStatus : 200),
    port: check?.type === "tcp" ? String(check.port) : "",
    timeout: String(check?.timeoutSeconds ?? 60),
  };
}

/** 入力に誤りがあれば、その説明を持つ `Error` を投げる。 */
export function toHealthCheck(form: HealthForm): HealthCheck | null {
  if (form.type === "none") return null;
  const timeoutSeconds = integer(form.timeout, 1, 600, "待つ時間の上限（秒）");
  if (form.type === "tcp") {
    return { type: "tcp", port: integer(form.port, 1, 65535, "確認するTCPポート"), timeoutSeconds };
  }
  // URLの可否は、接続する側の常駐プロセスが判断する。
  return {
    type: "http",
    url: form.url.trim(),
    expectedStatus: integer(form.status, 100, 599, "期待するステータス"),
    timeoutSeconds,
  };
}

export function integer(text: string, min: number, max: number, label: string): number {
  const value = Number(text);
  if (!/^\d+$/.test(text.trim()) || value < min || value > max) {
    throw new Error(`「${label}」には、${min}〜${max}の整数を指定してください。`);
  }
  return value;
}
