import { invoke } from "@tauri-apps/api/core";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import App from "./App";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

const info = { version: "0.1.0", protocol: 1, pid: 4321 };
const notRunning = { code: "not_running", message: "常駐プロセスが動いていません" };
let running: boolean;
let canStart: boolean;

const connectCalls = () =>
  vi.mocked(invoke).mock.calls.filter(([command]) => command === "connect_backend").length;
const advance = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));

beforeEach(() => {
  vi.useFakeTimers();
  running = false;
  canStart = true;
  vi.mocked(invoke).mockReset().mockImplementation(async (command) => {
    if (command === "connect_backend" && canStart) running = true;
    if (!running) throw notRunning;
    return info;
  });
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

test("起動すると接続し、バージョンとPIDを表示する", async () => {
  render(<App />);
  await advance(0);
  expect(screen.getByRole("status").textContent).toBe("バックエンド接続済み");
  expect(screen.getByText("0.1.0")).toBeTruthy();
  expect(screen.getByText("4321")).toBeTruthy();
  expect(screen.queryByRole("button", { name: "再接続" })).toBeNull();
});

test("切断を検知しても勝手に起動せず、再接続で復帰する", async () => {
  render(<App />);
  await advance(0);
  running = false;
  await advance(2000);
  expect(screen.getByRole("status").textContent).toBe("未接続");
  expect(screen.getByText(notRunning.message)).toBeTruthy();
  await advance(10_000);
  expect(screen.getByRole("status").textContent).toBe("未接続");
  expect(connectCalls()).toBe(1);

  fireEvent.click(screen.getByRole("button", { name: "再接続" }));
  await advance(0);
  expect(screen.getByRole("status").textContent).toBe("バックエンド接続済み");
  expect(connectCalls()).toBe(2);
});

test("最初の接続に失敗しても、画面と再接続ボタンを表示する", async () => {
  canStart = false;
  render(<App />);
  await advance(0);
  expect(screen.getByRole("status").textContent).toBe("未接続");
  expect(screen.getByRole("button", { name: "再接続" })).toBeTruthy();
});

test("CLIなどが常駐プロセスを起動すると、接続済みに戻る", async () => {
  canStart = false;
  render(<App />);
  await advance(0);
  running = true;
  await advance(2000);
  expect(screen.getByRole("status").textContent).toBe("バックエンド接続済み");
  expect(connectCalls()).toBe(1);
});
