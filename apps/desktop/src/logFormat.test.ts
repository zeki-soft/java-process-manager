import { expect, test } from "vitest";
import { formatLogText } from "./logFormat";

test("ANSIカラー・太字・256色・TrueColorを解析し、非SGR制御コードを除去する", () => {
  const raw =
    "\x1b]0;WindowTitle\x07\x1b[1;32mINFO\x1b[0m \x1b[38;5;208mSpring\x1b[0m \x1b[38;2;10;20;30mRGB\x1b[0m\x1b[2K\n";
  const result = formatLogText(raw, "");
  expect(result.lines).toHaveLength(1);
  expect(result.lines[0].plainText).toBe("INFO Spring RGB");
  expect(result.lines[0].spans[0]).toMatchObject({
    text: "INFO",
    style: { fontWeight: 700, color: "#57ab5a" },
  });
  expect(result.lines[0].spans[2]).toMatchObject({
    text: "Spring",
    style: { color: "rgb(255, 135, 0)" },
  });
  expect(result.lines[0].spans[4]).toMatchObject({
    text: "RGB",
    style: { color: "rgb(10, 20, 30)" },
  });
});

test("ANSIカラーがない行ではログレベルを色分けし、ANSIカラー付き行では元の色を保つ", () => {
  const raw = [
    "2026-12-29 ERROR Failed to bind port",
    "2026-12-29 WARN  Slow query detected",
    "2026-12-29 INFO  Started application",
    "\x1b[36m2026-12-29 ERROR already-colored\x1b[0m",
  ].join("\n");
  const result = formatLogText(raw, "");
  expect(result.lines[0].spans.find((s) => s.text === "ERROR")?.levelTone).toBe("error");
  expect(result.lines[1].spans.find((s) => s.text === "WARN")?.levelTone).toBe("warn");
  expect(result.lines[2].spans.find((s) => s.text === "INFO")?.levelTone).toBe("info");
  expect(result.lines[3].spans.every((s) => s.levelTone === undefined)).toBe(true);
});

test("ANSIコードをまたぐキーワードも大文字小文字を無視して検索・ハイライトできる", () => {
  const raw = "\x1b[32mOrder\x1b[0m\x1b[36mService\x1b[0m started\norderservice ready\n";
  const result = formatLogText(raw, "OrderService");
  expect(result.totalMatches).toBe(2);
  expect(result.matchedLines).toBe(2);
  expect(result.lines[0].spans.filter((s) => s.matchIndex === 0).map((s) => s.text).join("")).toBe(
    "OrderService",
  );
  expect(result.lines[1].spans.find((s) => s.matchIndex === 1)?.text).toBe("orderservice");
});
