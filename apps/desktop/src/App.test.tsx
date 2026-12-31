import { invoke } from "@tauri-apps/api/core";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import App from "./App";
import type { AppOverview, AppSettings, JavaProcess, LogFilter, Overview } from "./backend";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

const app = (id: string, fields: Partial<AppOverview> = {}): AppOverview => ({
  id,
  name: `${id}アプリ`,
  state: "stopped",
  pid: null,
  startedAt: null,
  uptimeSeconds: null,
  cpuPercent: null,
  memoryBytes: null,
  exitCode: null,
  exitedAt: null,
  stopReason: null,
  workingDirectory: `C:\\work\\${id}`,
  ports: [],
  configError: null,
  ...fields,
});
const running: Partial<AppOverview> = {
  state: "running",
  pid: 100,
  startedAt: "2026-12-28T00:00:00Z",
  uptimeSeconds: 7500,
  cpuPercent: 0.5,
  memoryBytes: 744 * 1024 * 1024,
  ports: [8080],
};
const idea: JavaProcess = {
  pid: 9032,
  name: "idea64.exe",
  command: "idea64.exe -Xmx2g",
  startedAt: "2026-12-28T00:12:00Z",
  uptimeSeconds: 90,
  cpuPercent: 3,
  memoryBytes: 2.5 * 1024 ** 3,
  workingDirectory: "C:\\ide",
  ports: null,
};
const notRunning = { code: "not_running", message: "常駐プロセスが動いていません" };
const formData: AppSettings = {
  id: "api", name: "apiアプリ", workingDirectory: "C:\\work\\api", jdk: null,
  jar: "api.jar", classpath: [], mainClass: null, jvmOptions: [], args: [], env: {}, logRetentionDays: null,
};

/** ログの応答。判定はRust側で確かめるので、ここでは部分一致とレベル名だけを見る。 */
const logLines = (text: string, filter: LogFilter) => {
  const all = text.split("\n");
  const query = filter.query.toLowerCase();
  const lines = all
    .filter((line) => !filter.minLevel || line.includes("ERROR"))
    .map((line) => {
      // eslint-disable-next-line no-control-regex
      const at = query ? line.replace(/\x1b\[[0-9;]*m/g, "").toLowerCase().indexOf(query) : -1;
      return { text: line, matches: at < 0 ? [] : [[at, at + query.length]] };
    })
    .filter((line) => !filter.matchesOnly || line.matches.length > 0);
  return { lines, totalLines: text === "" ? 0 : all.length, patternError: null as string | null, warning: null };
};
const logResponse = (text: string, args: Record<string, unknown>, start = 0) => ({
  ...logLines(text, args.filter as LogFilter), segments: [], start, end: start + 20, size: start + 20,
});

let daemon: boolean;
let data: Overview;
/** 操作ごとの応答。登録がなければ成功する。 */
let handlers: Record<string, (args: Record<string, unknown>) => unknown>;

const calls = (name: string) => vi.mocked(invoke).mock.calls.filter(([command]) => command === name);
const advance = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));
const row = (name: string) => screen.getByText(name).closest("tbody") as HTMLElement;
const button = (within_: HTMLElement, name: string) =>
  within(within_).getByRole<HTMLButtonElement>("button", { name });
const click = async (element: HTMLElement) => {
  fireEvent.click(element);
  await advance(0);
};
const open = async () => {
  render(<App />);
  await advance(0);
};

beforeEach(() => {
  vi.useFakeTimers({ now: new Date("2026-12-28T03:00:00Z") });
  daemon = false;
  handlers = {};
  data = {
    apps: [
      app("api", running),
      app("batch", { state: "failed", exitCode: 4294967295, stopReason: "exited", exitedAt: "2026-12-28T01:00:00Z" }),
      app("admin"),
    ],
    external: [idea],
    unreadableCount: 130,
    logicalProcessors: 8,
    appsFile: "C:\\config\\apps.json",
    configError: null,
  };
  vi.mocked(invoke).mockReset().mockImplementation(async (command, args) => {
    const handler = handlers[command];
    if (handler) return handler(args as Record<string, unknown>);
    if (command === "installed_jdks") return [];
    if (command === "connect_backend") daemon = true;
    if (!daemon) throw notRunning;
    return command === "overview" ? data : {};
  });
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

test("登録したアプリと、そのほかのJavaを分けて表示する", async () => {
  await open();
  expect(screen.getByRole("status").textContent).toBe("バックエンド接続済み");
  const api = row("apiアプリ");
  for (const text of ["C:\\work\\api", "実行中", "100", "8080"]) {
    expect(within(api).getByText(text)).toBeTruthy();
  }
  expect(within(api).queryByRole("button", { name: "起動" })).toBeNull();
  const batch = row("batchアプリ");
  expect(within(batch).getByText("異常終了")).toBeTruthy();
  expect(within(batch).getByText(/終了コード -1/)).toBeTruthy();
  expect(button(batch, "起動").disabled).toBe(false);

  const external = screen.getByRole("region", { name: /そのほかのJava/ });
  expect(within(external).getByText("idea64.exe")).toBeTruthy();
  expect(within(external).getByText("不明")).toBeTruthy();
  expect(within(external).getByText(/このツールで起動したものではありません/)).toBeTruthy();
  expect(within(external).queryByRole("button", { name: "再起動" })).toBeNull();
});

test("画面を隠している間は一覧を変えず、開き直したらすぐに読み直す", async () => {
  await open();
  handlers.overview = () => null;
  await advance(4000);
  expect(within(row("apiアプリ")).getByText("実行中")).toBeTruthy();
  expect(screen.getByRole("status").textContent).toBe("バックエンド接続済み");
  handlers.overview = () => ({ ...data, apps: [app("api")] });
  fireEvent.focus(window);
  await advance(0);
  expect(within(row("apiアプリ")).getByText("停止")).toBeTruthy();
});

test("JavaScriptの組み込みの名前と同じIDのアプリも操作できる", async () => {
  data = { ...data, apps: [app("constructor")], trayErrors: {} };
  await open();
  const target = row("constructorアプリ");
  expect(button(target, "設定").disabled).toBe(false);
  expect(within(target).queryByRole("alert")).toBeNull();
  await click(button(target, "起動"));
  expect(calls("start_app")).toHaveLength(1);
});

test("CPU・メモリ使用量と稼働時間を表示する", async () => {
  data.external.push({ ...idea, pid: 77, name: "locked.exe", ports: [], startedAt: null, uptimeSeconds: null, cpuPercent: null, memoryBytes: null });
  await open();
  const api = row("apiアプリ");
  for (const text of ["0.5%", "744 MB", "2時間5分"]) expect(within(api).getByText(text)).toBeTruthy();
  const ide = screen.getByText("idea64.exe").closest("tr") as HTMLElement;
  for (const text of ["3.0%", "2.5 GB", "1分"]) expect(within(ide).getByText(text)).toBeTruthy();
  // 読めない値は「不明」、止まっているアプリは「-」にする。
  const locked = screen.getByText("locked.exe").closest("tr") as HTMLElement;
  expect(within(locked).getAllByText("不明").length).toBeGreaterThanOrEqual(2);
  expect(within(row("adminアプリ")).queryByText("不明")).toBeNull();
});

test("1スレッド分以上のCPUを10秒続けて使ったら高負荷と示す", async () => {
  const load = (cpuPercent: number) => {
    data = {
      ...data,
      apps: data.apps.map((item) => (item.id === "api" ? { ...item, cpuPercent } : item)),
      external: [{ ...idea, cpuPercent }],
    };
  };
  const shown = () => screen.queryAllByText("高負荷").length;
  // 8スレッドのPCでは、1スレッド分が12.5%。測定の誤差で少し下がっても数える。
  load(12.3);
  await open();
  await advance(8000);
  expect(shown()).toBe(0);
  await advance(2000);
  expect(shown()).toBe(2);
  load(5);
  await advance(2000);
  expect(shown()).toBe(0);
  // 途中で下がったら、最初から数え直す。
  load(50);
  await advance(8000);
  expect(shown()).toBe(0);
  // 同じPIDでも、起動し直したものは別に数える。
  data = {
    ...data,
    apps: data.apps.map((item) => (item.id === "api" ? { ...item, startedAt: "2026-12-28T02:59:00Z" } : item)),
  };
  await advance(4000);
  expect(within(row("apiアプリ")).queryByText("高負荷")).toBeNull();
  expect(shown()).toBe(1);
});

test("新規登録では個別の引数と機密環境変数を保存する", async () => {
  handlers.app_settings = () => ({ revision: "missing", config: { ...formData, id: "", name: null }, protectedEnv: [], configError: null });
  handlers.save_app_settings = () => {
    data = { ...data, apps: [...data.apps, app("new-app")] };
    return { saved: true, warnings: [] };
  };
  await open();
  await click(screen.getByRole("button", { name: "アプリを追加" }));
  const dialog = screen.getByRole("dialog", { name: "アプリを追加" });
  fireEvent.change(within(dialog).getByLabelText("アプリID"), { target: { value: "new-app" } });
  await click(within(dialog).getByText("引数・環境変数・ポート"));
  await click(button(dialog, "アプリ引数を追加"));
  fireEvent.change(within(dialog).getByLabelText("アプリ引数 1"), { target: { value: "一つの 引数" } });
  await click(button(dialog, "環境変数を追加"));
  fireEvent.change(within(dialog).getByLabelText("環境変数名 1"), { target: { value: "SERVICE_TOKEN" } });
  await click(within(dialog).getByRole("checkbox", { name: "機密値" }));
  fireEvent.change(within(dialog).getByLabelText("環境変数の値 1"), { target: { value: "fixture-only" } });
  await click(button(dialog, "保存"));
  expect(calls("save_app_settings")[0][1]).toMatchObject({ draft: {
    revision: "missing", originalId: null, config: { id: "new-app", args: ["一つの 引数"], env: {} },
    protectedEnv: { SERVICE_TOKEN: "fixture-only" }, acceptPortWarnings: false,
  } });
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(screen.getByText("new-appアプリ")).toBeTruthy();
});

test("保存済みの機密値を表示せず、ポートの警告を確認して編集を保存する", async () => {
  handlers.app_settings = () => ({ revision: "known", config: { ...formData, ports: [8080] }, protectedEnv: ["SERVICE_TOKEN"], configError: null });
  handlers.save_app_settings = ({ draft }) => ({
    saved: (draft as { acceptPortWarnings: boolean }).acceptPortWarnings,
    warnings: ["TCPポート 8080 はPID 321が使用中です。"],
  });
  await open();
  await click(button(row("apiアプリ"), "設定"));
  const dialog = screen.getByRole("dialog", { name: "apiアプリの設定" });
  expect(within(dialog).getByLabelText<HTMLInputElement>("アプリID").readOnly).toBe(true);
  await click(within(dialog).getByText("引数・環境変数・ポート"));
  expect(within(dialog).getByLabelText<HTMLInputElement>("環境変数の値 1").value).toBe("");
  await click(button(dialog, "保存"));
  expect(within(dialog).getByRole("alert").textContent).toContain("TCPポート 8080");
  await click(button(dialog, "警告を確認して保存"));
  expect(calls("save_app_settings")[1][1]).toMatchObject({ draft: {
    revision: "known", originalId: "api", protectedEnv: { SERVICE_TOKEN: null }, acceptPortWarnings: true,
  } });
  expect(screen.queryByRole("dialog")).toBeNull();
});

test("保存済みの機密値を通常の値に変えるときは、値を入れ直すまで保存しない", async () => {
  handlers.app_settings = () => ({ revision: "known", config: formData, protectedEnv: ["SERVICE_TOKEN"], configError: null });
  handlers.save_app_settings = () => ({ saved: true, warnings: [] });
  await open();
  await click(button(row("apiアプリ"), "設定"));
  const dialog = screen.getByRole("dialog", { name: "apiアプリの設定" });
  const secret = within(dialog).getByRole("checkbox", { name: "機密値" });
  await click(secret);
  // 名前を変えても、元の値がなくなることに変わりはない。
  fireEvent.change(within(dialog).getByLabelText("環境変数名 1"), { target: { value: "TOKEN" } });
  await click(button(dialog, "保存"));
  expect(within(dialog).getByRole("alert").textContent).toContain("「SERVICE_TOKEN」");
  expect(calls("save_app_settings")).toHaveLength(0);

  // チェックを戻せば、保存済みの値を使い続ける。
  fireEvent.change(within(dialog).getByLabelText("環境変数名 1"), { target: { value: "SERVICE_TOKEN" } });
  await click(secret);
  await click(button(dialog, "保存"));
  expect(calls("save_app_settings")[0][1]).toMatchObject({ draft: { config: { env: {} }, protectedEnv: { SERVICE_TOKEN: null } } });

  await click(button(row("apiアプリ"), "設定"));
  const again = screen.getByRole("dialog", { name: "apiアプリの設定" });
  await click(within(again).getByRole("checkbox", { name: "機密値" }));
  fireEvent.change(within(again).getByLabelText("環境変数の値 1"), { target: { value: "plain" } });
  await click(button(again, "保存"));
  expect(calls("save_app_settings")[1][1]).toMatchObject({ draft: { config: { env: { SERVICE_TOKEN: "plain" } }, protectedEnv: {} } });
});

test("稼働中の登録を削除しても停止は要求しない", async () => {
  handlers.app_settings = () => ({ revision: "known", config: formData, protectedEnv: [], configError: null });
  handlers.delete_app_settings = () => {
    data = { ...data, apps: [app("api", { ...running, registered: false })] };
    return { deleted: true };
  };
  await open();
  await click(button(row("apiアプリ"), "設定"));
  const dialog = screen.getByRole("dialog", { name: "apiアプリの設定" });
  await click(button(dialog, "登録を削除…"));
  expect(within(dialog).getByText("実行中のJavaは動き続けます。")).toBeTruthy();
  await click(button(dialog, "登録を削除する"));
  expect(calls("delete_app_settings")).toEqual([["delete_app_settings", { id: "api", revision: "known" }]]);
  expect(calls("stop_app")).toHaveLength(0);
  expect(button(row("apiアプリ"), "停止").disabled).toBe(false);
  expect(button(row("apiアプリ"), "再起動").disabled).toBe(true);
});

test("起動完了の確認結果を、実行中のアプリの状態に示す", async () => {
  data = { ...data, apps: [
    app("web", { ...running, readiness: "starting" }),
    app("slow", { ...running, readiness: "timedOut" }),
    app("plain", running),
  ] };
  await open();
  expect(within(row("webアプリ")).getByText("起動中")).toBeTruthy();
  expect(within(row("webアプリ")).getByText("準備待ち")).toBeTruthy();
  expect(button(row("webアプリ"), "停止").disabled).toBe(false);
  expect(within(row("slowアプリ")).getByText("準備未確認")).toBeTruthy();
  expect(within(row("slowアプリ")).getByText("時間切れ")).toBeTruthy();
  expect(within(row("plainアプリ")).getByText("実行中")).toBeTruthy();
  expect(screen.getByRole("button", { name: "実行中 3" })).toBeTruthy();

  data = { ...data, apps: [app("web", { ...running, readiness: "ready" })] };
  await advance(2000);
  expect(within(row("webアプリ")).getByText("稼働中")).toBeTruthy();
});

test("起動完了の確認方法を設定し、誤りがあれば保存しない", async () => {
  handlers.app_settings = () => ({ revision: "known", config: formData, protectedEnv: [], configError: null });
  handlers.save_app_settings = () => ({ saved: true, warnings: [] });
  const saved = () => (calls("save_app_settings").at(-1)?.[1] as { draft: { config: AppSettings } }).draft.config.healthCheck;
  const edit = async () => {
    await click(button(row("apiアプリ"), "設定"));
    const dialog = screen.getByRole("dialog", { name: "apiアプリの設定" });
    const set = (label: string, value: string) =>
      fireEvent.change(within(dialog).getByLabelText(label), { target: { value } });
    return { dialog, set };
  };
  await open();
  let { dialog, set } = await edit();
  await click(button(dialog, "保存"));
  expect(saved()).toBeNull();

  ({ dialog, set } = await edit());
  set("確認方法", "http");
  set("確認するURL", " http://127.0.0.1:8080/actuator/health ");
  set("期待するステータス", "204");
  await click(button(dialog, "保存"));
  expect(saved()).toEqual({
    type: "http", url: "http://127.0.0.1:8080/actuator/health", expectedStatus: 204, timeoutSeconds: 60,
  });

  handlers.app_settings = () => ({
    revision: "known", config: { ...formData, healthCheck: { type: "tcp", port: 8080, timeoutSeconds: 90 } },
    protectedEnv: [], configError: null,
  });
  ({ dialog, set } = await edit());
  expect(within(dialog).getByLabelText<HTMLInputElement>("待つ時間の上限（秒）").value).toBe("90");
  for (const port of ["", "0", "65536", "80a"]) {
    set("確認するTCPポート", port);
    await click(button(dialog, "保存"));
    expect(within(dialog).getByRole("alert").textContent).toContain("確認するTCPポート");
  }
  set("確認するTCPポート", "8081");
  set("待つ時間の上限（秒）", "601");
  await click(button(dialog, "保存"));
  expect(within(dialog).getByRole("alert").textContent).toContain("1〜600");
  expect(calls("save_app_settings")).toHaveLength(2);
  set("待つ時間の上限（秒）", "30");
  await click(button(dialog, "保存"));
  expect(saved()).toEqual({ type: "tcp", port: 8081, timeoutSeconds: 30 });
});

test("自動再起動の予定と結果を示し、待っている間は取りやめられる", async () => {
  const restart = { attempt: 1, maxRetries: 3, nextRetryAt: null, exhausted: false };
  const failed: Partial<AppOverview> = { state: "failed", exitCode: 7, stopReason: "exited", exitedAt: "2026-12-28T01:00:00Z" };
  data = { ...data, apps: [
    app("wait", { ...failed, autoRestart: { ...restart, nextRetryAt: "2026-12-28T03:00:04Z", lastError: "ポートの重複" } }),
    app("dead", { ...failed, autoRestart: { ...restart, attempt: 3, exhausted: true } }),
    app("back", { ...running, autoRestart: { ...restart, attempt: 2 } }),
  ] };
  await open();
  const wait = row("waitアプリ");
  expect(within(wait).getByText("再起動待ち")).toBeTruthy();
  expect(within(wait).getByText("1/3回目")).toBeTruthy();
  expect(within(wait).getByText(/ポートの重複/)).toBeTruthy();
  expect(within(wait).getByText(/:00:04に自動で再起動します/)).toBeTruthy();
  expect(button(wait, "起動").disabled).toBe(false);
  const dead = row("deadアプリ");
  expect(within(dead).getByText("異常終了")).toBeTruthy();
  expect(within(dead).getByText("自動再起動に3回失敗")).toBeTruthy();
  expect(within(dead).queryByRole("button", { name: "再起動をやめる" })).toBeNull();
  expect(within(row("backアプリ")).getByText("実行中")).toBeTruthy();
  expect(within(row("backアプリ")).getByText("自動再起動 2/3回目")).toBeTruthy();

  handlers.stop_app = () => { data = { ...data, apps: [app("wait", failed)] }; };
  await click(button(wait, "再起動をやめる"));
  expect(calls("stop_app")).toEqual([["stop_app", { id: "wait", force: false }]]);
  expect(within(row("waitアプリ")).getByText("異常終了")).toBeTruthy();
});

test("閉じた欄に入力の誤りがあれば、保存を押したときに開いて示す", async () => {
  handlers.app_settings = () => ({ revision: "known", config: formData, protectedEnv: [], configError: null });
  await open();
  await click(button(row("apiアプリ"), "設定"));
  const input = within(screen.getByRole("dialog")).getByLabelText<HTMLInputElement>("ログの保持期間（日）");
  const section = input.closest("details") as HTMLDetailsElement;
  fireEvent.change(input, { target: { value: "999" } });
  expect(section.open).toBe(false);
  await click(button(screen.getByRole("dialog"), "保存"));
  expect(section.open).toBe(true);
  expect(calls("save_app_settings")).toHaveLength(0);
});

test("自動再起動を設定し、誤りがあれば保存しない", async () => {
  handlers.app_settings = () => ({ revision: "known", config: formData, protectedEnv: [], configError: null });
  handlers.save_app_settings = () => ({ saved: true, warnings: [] });
  const saved = () => (calls("save_app_settings").at(-1)?.[1] as { draft: { config: AppSettings } }).draft.config.autoRestart;
  const edit = async () => {
    await click(button(row("apiアプリ"), "設定"));
    return screen.getByRole("dialog", { name: "apiアプリの設定" });
  };
  const toggle = (dialog: HTMLElement) =>
    within(dialog).getByRole<HTMLInputElement>("checkbox", { name: "異常終了したら自動で再起動する" });
  await open();
  let dialog = await edit();
  expect(toggle(dialog).checked).toBe(false);
  await click(toggle(dialog));
  fireEvent.change(within(dialog).getByLabelText("最大回数"), { target: { value: "21" } });
  await click(button(dialog, "保存"));
  expect(within(dialog).getByRole("alert").textContent).toContain("1〜20");
  expect(calls("save_app_settings")).toHaveLength(0);
  fireEvent.change(within(dialog).getByLabelText("最大回数"), { target: { value: "5" } });
  await click(button(dialog, "保存"));
  expect(saved()).toEqual({ maxRetries: 5, delaySeconds: 2 });

  handlers.app_settings = () => ({
    revision: "known", config: { ...formData, autoRestart: { maxRetries: 5, delaySeconds: 10 } }, protectedEnv: [], configError: null,
  });
  dialog = await edit();
  expect(within(dialog).getByLabelText<HTMLInputElement>("最初の待ち時間（秒）").value).toBe("10");
  await click(toggle(dialog));
  await click(button(dialog, "保存"));
  expect(saved()).toBeNull();
});

/** 一覧の見出しとアプリを、表示の順に並べる。 */
const listing = () =>
  [...document.querySelectorAll(".app-table tbody")].map(
    (body) => body.querySelector(".group-name, .app-name")?.textContent,
  );
const groupRow = (name: string) =>
  [...document.querySelectorAll(".group-name")].find((item) => item.textContent === name)?.closest("tbody") as HTMLElement;
const setGroups = () => {
  data = { ...data, apps: [
    app("admin"),
    app("api", { ...running, group: "backend" }),
    app("web", { group: "front" }),
    app("batch", { group: "backend" }),
  ] };
};
const batchResult = (operation: string, group: string | null, results: object[]) => {
  const count = (outcome: string) => results.filter((item) => "outcome" in item && item.outcome === outcome).length;
  return { operation, group, succeeded: count("succeeded"), skipped: count("skipped"), failed: count("failed"), results };
};

test("グループごとにまとめて表示し、グループと状態で絞り込む", async () => {
  await open();
  expect(listing()).toEqual(["apiアプリ", "batchアプリ", "adminアプリ"]);
  expect(screen.queryByLabelText("グループで絞り込み")).toBeNull();

  setGroups();
  await advance(2000);
  expect(listing()).toEqual(["backend", "apiアプリ", "batchアプリ", "front", "webアプリ", "グループなし", "adminアプリ"]);
  expect(within(groupRow("backend")).getByText("実行中 1/2")).toBeTruthy();
  expect(within(groupRow("グループなし")).queryByRole("button")).toBeNull();

  await click(screen.getByRole("button", { name: "停止 3" }));
  expect(listing()).toEqual(["backend", "batchアプリ", "front", "webアプリ", "グループなし", "adminアプリ"]);
  fireEvent.change(screen.getByLabelText("グループで絞り込み"), { target: { value: "group:backend" } });
  expect(listing()).toEqual(["backend", "batchアプリ"]);
  await click(screen.getByRole("button", { name: "すべて 2" }));
  expect(listing()).toEqual(["backend", "apiアプリ", "batchアプリ"]);

  // 選んだグループがなくなったら、すべてを表示する。
  data = { ...data, apps: [app("admin")] };
  await advance(2000);
  expect(listing()).toEqual(["adminアプリ"]);
});

test("グループをまとめて起動し、失敗の理由を該当するアプリに示す", async () => {
  setGroups();
  data.apps.push(app("jobs", { group: "backend" }));
  let finish = () => {};
  handlers.batch_apps = () => new Promise((resolve) => {
    finish = () => resolve(batchResult("start", "backend", [
      { id: "api", name: "apiアプリ", outcome: "skipped" },
      { id: "batch", name: "batchアプリ", outcome: "failed", error: { code: "port_conflict", message: "TCPポート 8080 は使用中です" } },
      { id: "jobs", name: "jobsアプリ", outcome: "succeeded" },
    ]));
  });
  await open();
  await click(screen.getByRole("button", { name: "backendを起動" }));
  expect(calls("batch_apps")[0][1]).toEqual({ operation: "start", group: "backend" });
  expect(within(row("batchアプリ")).getByText("起動中…")).toBeTruthy();
  expect(within(row("apiアプリ")).queryByText("起動中…")).toBeNull();
  expect(within(row("webアプリ")).queryByText("起動中…")).toBeNull();
  expect(screen.getByRole<HTMLButtonElement>("button", { name: "backendを停止" }).disabled).toBe(true);

  finish();
  await advance(0);
  expect(screen.getByText(/backendの起動: 成功1、対象外1、失敗1（batchアプリ）/)).toBeTruthy();
  expect(within(row("batchアプリ")).getByText("TCPポート 8080 は使用中です")).toBeTruthy();
  await click(button(row("batchアプリ"), "警告を無視して起動"));
  expect(calls("start_app")[0][1]).toEqual({ id: "batch", allowPortConflict: true });
  await click(screen.getByRole("button", { name: "結果を閉じる" }));
  expect(screen.queryByText(/backendの起動/)).toBeNull();
});

test("全体の停止と再起動は、確認してから行う", async () => {
  setGroups();
  handlers.batch_apps = ({ operation }) => batchResult(String(operation), null, []);
  await open();
  for (const [label, operation] of [["停止", "stop"], ["再起動", "restart"]]) {
    await click(screen.getByRole("button", { name: `すべて${label}…` }));
    const dialog = screen.getByRole("dialog", { name: new RegExp(`すべて${label}しますか`) });
    expect(within(dialog).getByText("apiアプリ")).toBeTruthy();
    expect(within(dialog).queryByText("webアプリ")).toBeNull();
    const before = calls("batch_apps").length;
    await click(button(dialog, "キャンセル"));
    expect(calls("batch_apps").length).toBe(before);
    await click(screen.getByRole("button", { name: `すべて${label}…` }));
    await click(button(screen.getByRole("dialog"), `すべて${label}`));
    expect(calls("batch_apps").at(-1)?.[1]).toEqual({ operation, group: null });
    expect(screen.queryByRole("dialog")).toBeNull();
  }

  handlers.batch_apps = () => { throw { code: "timeout", message: "応答がありません" }; };
  await click(screen.getByRole("button", { name: "すべて起動" }));
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(screen.getByText(/全体の起動: 応答がありません/)).toBeTruthy();
});

test("自動再起動を待つアプリも、一括の停止の対象にする", async () => {
  data.apps = [app("api", {
    state: "failed", exitCode: 7, stopReason: "exited", exitedAt: "2026-12-28T02:59:58Z", group: "backend",
    autoRestart: { attempt: 1, maxRetries: 3, nextRetryAt: "2026-12-28T03:01:00Z", exhausted: false },
  })];
  await open();
  const enabled = (name: string) => !screen.getByRole<HTMLButtonElement>("button", { name }).disabled;
  expect(enabled("backendを停止")).toBe(true);
  expect(enabled("backendを起動")).toBe(true);
  expect(enabled("backendを再起動")).toBe(false);
  expect(enabled("すべて再起動…")).toBe(false);
});

test("設定でグループを入力し、今あるグループを候補に出す", async () => {
  setGroups();
  handlers.app_settings = () => ({ revision: "known", config: { ...formData, group: "backend" }, protectedEnv: [], configError: null });
  handlers.save_app_settings = () => ({ saved: true, warnings: [] });
  await open();
  const saved = () => (calls("save_app_settings").at(-1)?.[1] as { draft: { config: AppSettings } }).draft.config.group;
  for (const [value, expected] of [[" front ", "front"], ["  ", null]]) {
    await click(button(row("apiアプリ"), "設定"));
    const dialog = screen.getByRole("dialog");
    const input = within(dialog).getByLabelText<HTMLInputElement>("グループ");
    expect(input.value).toBe("backend");
    expect([...(input.list?.options ?? [])].map((option) => option.value)).toEqual(["backend", "front"]);
    fireEvent.change(input, { target: { value } });
    await click(button(dialog, "保存"));
    expect(saved()).toBe(expected);
  }
});

test("ビルドを設定したアプリだけ、ビルドして起動・再起動できる", async () => {
  data.apps = [app("api", { ...running, canBuild: true }), app("batch", { canBuild: true }), app("admin")];
  handlers.start_app = ({ allowPortConflict }) => {
    if (!allowPortConflict) throw { code: "port_conflict", message: "TCPポート 8080 は使用中です" };
  };
  await open();
  expect(within(row("adminアプリ")).queryByRole("button", { name: /ビルド/ })).toBeNull();
  await click(button(row("apiアプリ"), "ビルドして再起動"));
  expect(calls("restart_app").at(-1)?.[1]).toEqual({ id: "api", build: true });
  await click(button(row("apiアプリ"), "再起動"));
  expect(calls("restart_app").at(-1)?.[1]).toEqual({ id: "api" });

  // 重複を無視してやり直すときも、頼まれたビルドを行う。
  await click(button(row("batchアプリ"), "ビルドして起動"));
  await click(button(row("batchアプリ"), "警告を無視して起動"));
  expect(calls("start_app").map(([, args]) => args)).toEqual([
    { id: "batch", build: true },
    { id: "batch", build: true, allowPortConflict: true },
  ]);
});

test("ビルド中は中止だけができ、中止を失敗として扱わない", async () => {
  data.apps = [app("api", { canBuild: true })];
  let reject = (_: unknown) => {};
  handlers.start_app = () => new Promise((_, fail) => { reject = fail; });
  handlers.stop_app = () => {
    data = { ...data, apps: [app("api", { canBuild: true })] };
    reject({ code: "build_cancelled", message: "ビルドを中止しました" });
  };
  await open();
  await click(button(row("apiアプリ"), "ビルドして起動"));
  expect(within(row("apiアプリ")).getByText("ビルド中…")).toBeTruthy();
  data = { ...data, apps: [app("api", { canBuild: true, buildingSince: "2026-12-28T03:00:00Z" })] };
  await advance(2000);
  const api = row("apiアプリ");
  expect(within(api).getByText("ビルド中")).toBeTruthy();
  expect(within(api).queryByRole("button", { name: /起動/ })).toBeNull();
  expect(button(api, "設定").disabled).toBe(true);
  expect(screen.getByRole<HTMLButtonElement>("button", { name: "すべて起動" }).disabled).toBe(true);
  expect(screen.getByRole<HTMLButtonElement>("button", { name: "すべて停止…" }).disabled).toBe(false);

  await click(button(api, "ビルドを中止"));
  expect(calls("stop_app")).toEqual([["stop_app", { id: "api", force: false }]]);
  expect(screen.queryByRole("alert")).toBeNull();
  expect(button(row("apiアプリ"), "ビルドして起動").disabled).toBe(false);
});

test("ビルドの失敗の理由から、ビルドのログを開ける", async () => {
  data.apps = [app("api", { canBuild: true, configError: "jarが見つかりません: C:\\work\\api\\api.jar" })];
  handlers.restart_app = handlers.start_app = () => {
    throw { code: "build_failed", message: "アプリ「api」のビルドに失敗しました（終了コード 1）" };
  };
  handlers.log_runs = () => [{ id: "latest", startedAt: "2026-12-28T03:00:00Z" }, { id: "build", startedAt: null }];
  handlers.log_page = (args) => logResponse(`${args.run}の出力`, args);
  await open();
  // jarがまだないだけなら、誤りとして扱わず、ビルドを勧める。
  const api = row("apiアプリ");
  expect(within(api).getByText("未ビルド")).toBeTruthy();
  expect(within(api).queryByText("設定エラー")).toBeNull();
  expect(button(api, "起動").disabled).toBe(true);
  await click(button(api, "ビルドして起動"));
  expect(within(api).getByRole("alert").textContent).toContain("終了コード 1");
  await click(button(api, "ビルドのログ"));
  const dialog = screen.getByRole("dialog");
  expect(within(dialog).getByText("buildの出力")).toBeTruthy();
  expect(within(dialog).queryByRole("button", { name: /stderr/ })).toBeNull();
  expect(within(dialog).getByRole("option", { name: "最新のビルド" })).toBeTruthy();
  fireEvent.change(within(dialog).getByLabelText("起動履歴"), { target: { value: "" } });
  await advance(0);
  expect(within(dialog).getByText("latestの出力")).toBeTruthy();
});

test("まだ起動していないアプリでは、ビルドの出力を起動のログとして表示しない", async () => {
  handlers.log_runs = () => [{ id: "build", startedAt: null }];
  await open();
  await click(button(row("adminアプリ"), "ログ"));
  expect(within(screen.getByRole("dialog")).getByText("この出力のログはありません。")).toBeTruthy();
  expect(calls("log_page")).toHaveLength(0);
});

test("ビルドを設定し、誤りがあれば保存しない", async () => {
  handlers.app_settings = () => ({ revision: "known", config: formData, protectedEnv: [], configError: null });
  handlers.save_app_settings = () => ({ saved: true, warnings: [] });
  const saved = () => (calls("save_app_settings").at(-1)?.[1] as { draft: { config: AppSettings } }).draft.config.build;
  const edit = async () => {
    await click(button(row("apiアプリ"), "設定"));
    return screen.getByRole("dialog");
  };
  await open();
  let dialog = await edit();
  fireEvent.change(within(dialog).getByLabelText("ビルドコマンド"), { target: { value: " ./gradlew bootJar " } });
  fireEvent.change(within(dialog).getByLabelText("制限時間（秒）"), { target: { value: "3601" } });
  await click(button(dialog, "保存"));
  expect(within(dialog).getByRole("alert").textContent).toContain("1〜3600");
  expect(calls("save_app_settings")).toHaveLength(0);
  fireEvent.change(within(dialog).getByLabelText("制限時間（秒）"), { target: { value: "900" } });
  await click(button(dialog, "保存"));
  expect(saved()).toEqual({ command: "./gradlew bootJar", timeoutSeconds: 900, workingDirectory: null });

  handlers.app_settings = () => ({
    revision: "known",
    config: { ...formData, build: { command: "mvn package", timeoutSeconds: 600, workingDirectory: "C:\\parent" } },
    protectedEnv: [], configError: null,
  });
  dialog = await edit();
  expect(within(dialog).getByLabelText<HTMLInputElement>("実行するフォルダ").value).toBe("C:\\parent");
  fireEvent.change(within(dialog).getByLabelText("ビルドコマンド"), { target: { value: "" } });
  await click(button(dialog, "保存"));
  expect(saved()).toBeNull();
});

test("状態で絞り込む", async () => {
  await open();
  await click(screen.getByRole("button", { name: "異常終了 1" }));
  expect(screen.queryByText("apiアプリ")).toBeNull();
  expect(screen.getByText("batchアプリ")).toBeTruthy();
  expect(screen.getByText("idea64.exe")).toBeTruthy();
  data = { ...data, apps: [app("api", running)] };
  await advance(2000);
  expect(screen.getByText("この状態のアプリはありません")).toBeTruthy();
});

test("起動中は二重に押せず、終わると状態が変わる", async () => {
  let finish = () => {};
  handlers.start_app = () => new Promise<void>((resolve) => (finish = resolve));
  await open();
  await click(button(row("adminアプリ"), "起動"));
  expect(calls("start_app")).toEqual([["start_app", { id: "admin" }]]);
  expect(within(row("adminアプリ")).getByText("起動中…")).toBeTruthy();
  expect(button(row("adminアプリ"), "起動").disabled).toBe(true);
  expect(button(row("apiアプリ"), "停止").disabled).toBe(false);

  data = { ...data, apps: [app("admin", running)] };
  finish();
  await advance(0);
  expect(within(row("adminアプリ")).getByText("実行中")).toBeTruthy();
});

test("操作の前に始めた更新が後から届いても、表示を戻さない", async () => {
  await open();
  const old = data;
  let deliverOld = () => {};
  handlers.overview = () => new Promise((resolve) => (deliverOld = () => resolve(old)));
  await advance(2000);
  delete handlers.overview;
  data = { ...data, apps: [app("admin", running)] };
  await click(button(row("adminアプリ"), "起動"));
  expect(within(row("adminアプリ")).getByText("実行中")).toBeTruthy();
  deliverOld();
  await advance(0);
  expect(within(row("adminアプリ")).getByText("実行中")).toBeTruthy();
});

test("起動の失敗を行の下に示し、次の操作で消す", async () => {
  handlers.start_app = () => {
    throw { code: "app_start_failed", message: "起動できません\n--- err.log\nport in use" };
  };
  await open();
  await click(button(row("adminアプリ"), "起動"));
  expect(within(row("adminアプリ")).getByRole("alert").textContent).toContain("port in use");
  delete handlers.start_app;
  await click(button(row("adminアプリ"), "起動"));
  expect(screen.queryByRole("alert")).toBeNull();
});

test("正常終了しないときだけ、強制終了を選べる", async () => {
  handlers.stop_app = ({ force }) => {
    if (!force) throw { code: "stop_timeout", message: "10秒待っても終了しません" };
  };
  await open();
  expect(within(row("apiアプリ")).queryByRole("button", { name: "強制終了" })).toBeNull();
  await click(button(row("apiアプリ"), "停止"));
  await click(button(row("apiアプリ"), "強制終了"));
  expect(calls("stop_app").map(([, args]) => args)).toEqual([
    { id: "api", force: false },
    { id: "api", force: true },
  ]);

  // 時間切れの後で自分から終了したら、古い案内は消す。
  await click(button(row("apiアプリ"), "停止"));
  expect(screen.getByRole("alert")).toBeTruthy();
  data = { ...data, apps: [app("api", { stopReason: "requested", exitCode: 130 })] };
  await advance(2000);
  expect(screen.queryByRole("alert")).toBeNull();
});

test("Gitワークツリー情報と削除済みワークツリーの残存プロセス警告を表示する", async () => {
  data = {
    ...data,
    apps: [
      app("wt-a", {
        ...running,
        git: {
          repository: "demo-repo",
          worktreePath: "C:\\work\\demo-repo-feature",
          branch: "feature/a",
          missing: true,
        },
        orphanedWorktree: true,
        portWarnings: ["TCPポート 8080 はアプリ「wt-b」でも使用予定です。"],
      }),
    ],
    external: [
      {
        ...idea,
        git: { repository: "ext-repo", worktreePath: "C:\\work\\ext", branch: "main" },
        workingDirectoryMissing: true,
      },
    ],
  };
  await open();
  expect(within(row("wt-aアプリ")).getByText("demo-repo @ feature/a")).toBeTruthy();
  expect(within(row("wt-aアプリ")).getByText("削除済みワークツリー")).toBeTruthy();
  expect(screen.getByText(/削除済みワークツリーの残存プロセスです/)).toBeTruthy();
  expect(screen.getByText(/TCPポート 8080/)).toBeTruthy();
  expect(screen.getByText("ext-repo @ main")).toBeTruthy();
  expect(screen.getByText("削除済みフォルダ")).toBeTruthy();
});

test("起動前のポート重複エラーから警告を無視して起動できる", async () => {
  handlers.start_app = ({ allowPortConflict }) => {
    if (!allowPortConflict) {
      throw { code: "port_conflict", message: "起動前にポートの重複を検出しました:\nTCPポート 8080 はアプリ「api」が使用中です。" };
    }
  };
  await open();
  await click(button(row("adminアプリ"), "起動"));
  expect(within(row("adminアプリ")).getByRole("alert").textContent).toContain("TCPポート 8080");
  await click(button(row("adminアプリ"), "警告を無視して起動"));
  expect(calls("start_app").map(([, args]) => args)).toEqual([
    { id: "admin" },
    { id: "admin", allowPortConflict: true },
  ]);
});

test("設定画面でGitワークツリーを検出し、別ワークツリー用に複製して保存できる", async () => {
  handlers.app_settings = () => ({ revision: "known", config: formData, protectedEnv: [], configError: null });
  handlers.inspect_git = () => ({
    current: { repository: "demo-repo", worktreePath: "C:\\work\\demo-main", branch: "main" },
    worktrees: [
      { repository: "demo-repo", worktreePath: "C:\\work\\demo-main", branch: "main" },
      { repository: "demo-repo", worktreePath: "C:\\work\\demo-feat", branch: "feature/b" },
    ],
  });
  handlers.save_app_settings = () => ({ saved: true, warnings: [] });
  await open();
  await click(button(row("apiアプリ"), "設定"));
  const dialog = screen.getByRole("dialog", { name: "apiアプリの設定" });
  await click(button(dialog, "別ワークツリー用に複製"));
  expect(within(dialog).getByLabelText<HTMLInputElement>("アプリID").readOnly).toBe(false);
  fireEvent.change(within(dialog).getByLabelText("アプリID"), { target: { value: "api-feat" } });
  await click(within(dialog).getByText("Gitワークツリー（任意）"));
  await click(button(dialog, "demo-repo @ feature/b"));
  await click(button(dialog, "保存"));
  expect(calls("save_app_settings")[0][1]).toMatchObject({
    draft: {
      originalId: null,
      config: {
        id: "api-feat",
        workingDirectory: "C:\\work\\demo-feat",
        git: {
          repository: "demo-repo",
          worktreePath: "C:\\work\\demo-feat",
          branch: "feature/b",
        },
      },
    },
  });
});

test("Windowsログオン時の自動起動を切り替えられる", async () => {
  let enabled = false;
  handlers.autostart_status = () => enabled;
  handlers.set_autostart = ({ enabled: next }) => {
    enabled = Boolean(next);
    return enabled;
  };
  await open();
  const checkbox = screen.getByRole<HTMLInputElement>("checkbox", { name: "ログオン時に自動起動" });
  expect(checkbox.checked).toBe(false);
  await click(checkbox);
  expect(calls("set_autostart")).toEqual([["set_autostart", { enabled: true }]]);
  expect(checkbox.checked).toBe(true);

  handlers.set_autostart = () => {
    throw { code: "autostart_error", message: "レジストリに書き込めません" };
  };
  await click(checkbox);
  expect(screen.getByRole("alert").textContent).toContain("レジストリに書き込めません");
  expect(checkbox.checked).toBe(true);
});

test("MCP等で設定された任意のプロセス表示名を一覧と確認ダイアログに表示する", async () => {
  data = {
    ...data,
    apps: [app("api", { ...running, displayName: "受注API (検証中)" })],
    external: [{ ...idea, name: "java.exe", displayName: "請求Spring Boot" }],
  };
  await open();
  expect(screen.getByText("受注API (検証中)")).toBeTruthy();
  expect(screen.getByText("請求Spring Boot")).toBeTruthy();
  expect(screen.getByText("(java.exe)")).toBeTruthy();
  await click(button(row("請求Spring Boot"), "強制終了…"));
  expect(
    screen.getByRole("dialog", { name: "請求Spring Boot / java.exe（PID 9032）を強制終了しますか？" }),
  ).toBeTruthy();
});

test("管理画面内のログプレビュー画面を開閉・行選択連動・出力切替・詳細ログ移行できる", async () => {
  let tick = 0;
  handlers.log_runs = ({ id }) => [{ id: `run-${id}`, startedAt: "2026-12-29T00:00:00Z" }];
  handlers.log_page = (args) => logResponse(`${args.id}:${args.stream}:line-${++tick}`, args);

  await open();
  // 初期状態では閉じており、ログ取得は行わない。
  expect(screen.queryByRole("region", { name: "ログプレビュー" })).toBeNull();
  expect(calls("log_runs")).toHaveLength(0);

  // ログプレビューを開くと実行中アプリ（api）が選択されて表示される。
  await click(screen.getByRole("button", { name: "ログプレビュー" }));
  const preview = screen.getByRole("region", { name: "ログプレビュー" });
  expect(within(preview).getByText(/api:stdout:line-1/)).toBeTruthy();

  // 1秒後に自動追尾で更新される。
  await advance(1000);
  expect(within(preview).getByText(/api:stdout:line-2/)).toBeTruthy();

  // stderr に切り替えられる。
  await click(button(preview, "stderr"));
  expect(within(preview).getByText(/api:stderr:line-3/)).toBeTruthy();

  // 一覧の別アプリ行をクリックするとプレビュー対象が切り替わる。
  await click(row("adminアプリ").querySelector("tr")!);
  expect(within(preview).getByText(/admin:stderr:line-4/)).toBeTruthy();

  // 「詳細ログ…」から既存のモーダルダイアログを開ける。
  await click(button(preview, "詳細ログ…"));
  expect(screen.getByRole("dialog", { name: "adminアプリのコンソールログ" })).toBeTruthy();
  await click(button(screen.getByRole("dialog"), "閉じる"));

  // プレビューを閉じられる。
  await click(within(preview).getByRole("button", { name: "ログプレビューを閉じる" }));
  expect(screen.queryByRole("region", { name: "ログプレビュー" })).toBeNull();
});

test("更新を確認し、新バージョンがあれば通知バナーからアップデートを実行できる", async () => {
  handlers.check_update = () => ({ status: "upToDate", currentVersion: "0.1.0" });
  await open();
  // 起動時の自動チェックで最新ならバナーは出ない。
  expect(screen.queryByText(/最新バージョンです/)).toBeNull();

  // 手動確認では「最新バージョンです」を表示する。
  await click(screen.getByRole("button", { name: "更新を確認" }));
  expect(screen.getByText(/最新バージョンです（v0\.1\.0）/)).toBeTruthy();

  // 更新がある場合は「今すぐ更新」から install_update を呼べる。
  handlers.check_update = () => ({
    status: "available",
    currentVersion: "0.1.0",
    version: "0.2.0",
    date: "2026-12-29T00:00:00Z",
    body: "不具合修正とログプレビュー追加",
  });
  handlers.install_update = () => undefined;
  await click(screen.getByRole("button", { name: "更新を確認" }));
  expect(screen.getByText(/v0\.2\.0/)).toBeTruthy();
  expect(screen.getByText("不具合修正とログプレビュー追加")).toBeTruthy();
  await click(screen.getByRole("button", { name: "今すぐ更新" }));
  expect(calls("install_update")).toHaveLength(1);
});

test("更新適用に失敗した場合はエラーを表示する", async () => {
  handlers.check_update = () => ({
    status: "available",
    currentVersion: "0.1.0",
    version: "0.2.0",
    date: null,
    body: null,
  });
  handlers.install_update = () => {
    throw { code: "update_download_failed", message: "署名検証に失敗しました" };
  };
  await open();
  await click(screen.getByRole("button", { name: "今すぐ更新" }));
  expect(screen.getByRole("alert").textContent).toContain("署名検証に失敗しました");
});

test("ログプレビューと詳細ログでANSIカラー・ログレベル色分け・検索絞り込みができる", async () => {
  handlers.log_runs = () => [{ id: "run-1", startedAt: "2026-12-29T00:00:00Z" }];
  handlers.search_log = handlers.log_page = (args) => logResponse(
    [
      "\x1b[32mStarted\x1b[0m OrderService on 8080",
      "2026-12-29 ERROR Failed to connect OrderService",
      "2026-12-29 WARN  Retry scheduled",
    ].join("\n"),
    args,
  );

  await open();
  await click(screen.getByRole("button", { name: "ログプレビュー" }));
  const preview = screen.getByRole("region", { name: "ログプレビュー" });
  expect(preview.textContent).not.toContain("\x1b[");
  expect(preview.querySelector(".log-lvl-error")?.textContent).toBe("ERROR");
  expect(preview.querySelector(".log-lvl-warn")?.textContent).toBe("WARN");

  const searchInput = within(preview).getByRole("searchbox", { name: "ログを検索" });
  fireEvent.change(searchInput, { target: { value: "orderservice" } });
  await advance(200);
  expect(within(preview).getByText("1 / 2 件")).toBeTruthy();
  await click(within(preview).getByRole("button", { name: "次の候補" }));
  expect(within(preview).getByText("2 / 2 件")).toBeTruthy();

  await click(within(preview).getByRole("button", { name: "一致行のみ" }));
  expect(within(preview).queryByText(/Retry scheduled/)).toBeNull();
  expect(within(preview).getByText(/Failed to connect/)).toBeTruthy();

  // 詳細ログモーダルでも同様に検索できる。
  await click(button(preview, "詳細ログ…"));
  const dialog = screen.getByRole("dialog", { name: "apiアプリのコンソールログ" });
  const dialogSearch = within(dialog).getByRole("searchbox", { name: "ログを検索" });
  fireEvent.change(dialogSearch, { target: { value: "Retry" } });
  await advance(200);
  expect(within(dialog).getByText("1 / 1 件")).toBeTruthy();
});

test("詳細ログ画面では、起動のログ全体から絞り込む", async () => {
  handlers.log_runs = () => [{ id: "run-1", startedAt: "2026-12-29T00:00:00Z" }];
  handlers.log_page = (args) => logResponse("INFO 最新のページ", args, 20);
  let revision = "1";
  handlers.search_log = (args) => (args.known === revision ? null : {
    ...logLines("ERROR 古い失敗\nINFO 途中\nERROR 新しい失敗", args.filter as LogFilter), matchedLines: revision === "1" ? 2 : 1500, revision,
  });
  handlers.save_log_text = () => true;
  await open();
  await click(button(row("apiアプリ"), "ログ"));
  const dialog = screen.getByRole("dialog");
  expect(within(dialog).getByText(/最新のページ/)).toBeTruthy();
  expect(button(dialog, "このファイルの前のページ").disabled).toBe(false);

  await click(button(dialog, "ERROR"));
  expect(within(dialog).getByText(/古い失敗/)).toBeTruthy();
  expect(within(dialog).queryByText(/最新のページ/)).toBeNull();
  expect(within(dialog).getByText("この起動のログ全体から、条件に合う2行を表示しています")).toBeTruthy();
  expect(button(dialog, "このファイルの前のページ").disabled).toBe(true);
  expect(calls("search_log")[0][1]).toEqual({
    id: "api", run: "run-1", stream: "stdout", known: null,
    filter: { query: "", caseSensitive: false, regex: false, matchesOnly: false, minLevel: "error" },
  });
  // 増えていなければ、前の結果を残す。
  await advance(1000);
  expect(calls("search_log")[1][1]).toMatchObject({ known: "1" });
  expect(within(dialog).getByText(/古い失敗/)).toBeTruthy();
  revision = "2";
  await advance(1000);
  expect(within(dialog).getByText("この起動のログ全体で条件に合う1,500行のうち、新しい2行を表示しています")).toBeTruthy();
  await click(button(dialog, "表示を保存…"));
  expect(calls("save_log_text")[0][1]).toEqual({ text: "ERROR 古い失敗\nERROR 新しい失敗" });

  await click(button(dialog, "すべて"));
  expect(within(dialog).getByText(/最新のページ/)).toBeTruthy();
  expect(calls("search_log")).toHaveLength(3);
});

test("検索の種類を切り替え、正規表現の誤りを示してもログは残す", async () => {
  handlers.log_runs = () => [{ id: "run-1", startedAt: "2026-12-29T00:00:00Z" }];
  handlers.log_page = (args) => {
    const { query, regex } = args.filter as LogFilter;
    const broken = regex && query === "(a";
    return {
      ...logResponse("INFO (a) 起動", args),
      patternError: broken ? "正規表現が正しくありません: unclosed group" : null,
    };
  };
  await open();
  await click(screen.getByRole("button", { name: "ログプレビュー" }));
  const preview = screen.getByRole("region", { name: "ログプレビュー" });
  fireEvent.change(within(preview).getByRole("searchbox"), { target: { value: "(a" } });
  // 入力が落ち着くまで調べない。
  const before = calls("log_page").length;
  await advance(100);
  expect(calls("log_page")).toHaveLength(before);
  await advance(100);
  expect(within(preview).getByText("1 / 1 件")).toBeTruthy();
  await click(button(preview, "大文字と小文字を区別"));
  await click(button(preview, "正規表現"));
  expect(calls("log_page").at(-1)?.[1]).toMatchObject({ filter: { query: "(a", caseSensitive: true, regex: true } });
  expect(within(preview).getByRole("alert").textContent).toContain("unclosed group");
  expect(preview.querySelector(".dock-console")?.textContent).toContain("起動");
  expect(within(preview).queryByText(/最新の64KBだけ/)).toBeNull();
  await click(button(preview, "ERROR"));
  expect(within(preview).getByText(/最新の64KBだけを絞り込んでいます/)).toBeTruthy();
  expect(within(preview).getByText("条件に合う行はありません。")).toBeTruthy();
});

test("ログのフォルダを開き、開けなければ理由を示す", async () => {
  handlers.log_runs = () => [{ id: "latest", startedAt: "2026-12-28T03:00:00Z" }, { id: "older", startedAt: "2026-12-27T03:00:00Z" }];
  handlers.log_page = (args) => logResponse("出力", args);
  await open();
  await click(screen.getByRole("button", { name: "ログプレビュー" }));
  const preview = screen.getByRole("region", { name: "ログプレビュー" });
  await click(button(preview, "フォルダを開く"));
  await click(button(preview, "詳細ログ…"));
  const dialog = screen.getByRole("dialog");
  fireEvent.change(within(dialog).getByLabelText("起動履歴"), { target: { value: "older" } });
  await click(button(dialog, "フォルダを開く"));
  expect(calls("open_log_folder").map(([, args]) => args)).toEqual([
    { id: "api", run: "latest" },
    { id: "api", run: "older" },
  ]);
  handlers.open_log_folder = () => {
    throw { code: "log_io", message: "ログのフォルダは、まだ作られていません" };
  };
  await click(button(dialog, "フォルダを開く"));
  expect(within(dialog).getByText("ログのフォルダは、まだ作られていません")).toBeTruthy();
});

test("見つかったJDKから選べ、パスを直接書くこともできる", async () => {
  handlers.installed_jdks = () => [
    { path: "C:\\Java\\jdk-23", version: "23.0.1", jre: false, javaHome: false },
    { path: "C:\\Java\\jdk-21", version: "21.0.5", jre: false, javaHome: true },
    { path: "C:\\Java\\old", version: null, jre: true, javaHome: false },
  ];
  // 保存済みのパスは、書き方が違っても同じ候補として選ぶ。
  handlers.app_settings = () => ({
    revision: "known", config: { ...formData, jdk: "c:/java/JDK-21/" }, protectedEnv: [], configError: null,
  });
  handlers.save_app_settings = () => ({ saved: true, warnings: [] });
  await open();
  await click(button(row("apiアプリ"), "設定"));
  const dialog = screen.getByRole("dialog");
  const select = within(dialog).getByLabelText<HTMLSelectElement>("JDK");
  const folder = within(dialog).getByLabelText<HTMLInputElement>("JDKのフォルダ");
  const shown = () => select.selectedOptions[0].textContent;
  expect([...select.options].map((option) => option.textContent)).toEqual([
    "自動（JAVA_HOME または PATH）",
    "JDK 23.0.1 — C:\\Java\\jdk-23",
    "JDK 21.0.5 — C:\\Java\\jdk-21（JAVA_HOME）",
    "JRE（版不明） — C:\\Java\\old",
    "一覧にないフォルダ（下の欄で指定）",
  ]);
  expect(shown()).toContain("21.0.5");
  expect(folder.value).toBe("c:/java/JDK-21/");

  fireEvent.change(select, { target: { value: "" } });
  expect(folder.value).toBe("");
  fireEvent.change(select, { target: { value: "?" } });
  expect(shown()).toContain("一覧にない");
  expect(document.activeElement).toBe(folder);
  fireEvent.change(folder, { target: { value: "D:\\custom" } });
  expect(shown()).toContain("一覧にない");
  fireEvent.change(select, { target: { value: "C:\\Java\\jdk-23" } });
  expect(folder.value).toBe("C:\\Java\\jdk-23");
  await click(button(dialog, "保存"));
  expect(calls("save_app_settings")[0][1]).toMatchObject({ draft: { config: { jdk: "C:\\Java\\jdk-23" } } });
});

test("JDKを探せなくても、パスを書いて保存できる", async () => {
  handlers.installed_jdks = () => {
    throw { code: "jdk_search", message: "失敗" };
  };
  handlers.app_settings = () => ({ revision: "known", config: formData, protectedEnv: [], configError: null });
  handlers.save_app_settings = () => ({ saved: true, warnings: [] });
  await open();
  await click(button(row("apiアプリ"), "設定"));
  const dialog = screen.getByRole("dialog");
  expect(within(dialog).queryByRole("alert")).toBeNull();
  fireEvent.change(within(dialog).getByLabelText("JDKのフォルダ"), { target: { value: "D:\\jdk" } });
  await click(button(dialog, "保存"));
  expect(calls("save_app_settings")[0][1]).toMatchObject({ draft: { config: { jdk: "D:\\jdk" } } });
});

test("MCPの接続設定を選んでコピーする", async () => {
  const path = "C:\\Java Process Manager\\java-manager.exe";
  data.apps.push(app("x --allow-app admin", { configError: "idが正しくありません" }));
  handlers.mcp_server_path = () => path;
  const writeText = vi.fn(async (_text: string) => {});
  vi.stubGlobal("navigator", { clipboard: { writeText } });
  await open();
  await click(screen.getByRole("button", { name: "MCP接続…" }));
  const dialog = screen.getByRole("dialog");
  const copy = button(dialog, "コピー");
  await click(copy);
  expect(writeText).toHaveBeenLastCalledWith(`claude mcp add --scope user java-process-manager -- "${path}" mcp`);
  expect(within(dialog).getByRole("status").textContent).toBe("コピーしました。");

  // 選び直したら、前の結果を示さない。
  await click(button(dialog, "参照だけ"));
  expect(within(dialog).queryByRole("status")).toBeNull();
  await click(button(dialog, "選んだアプリだけ"));
  expect(copy.disabled).toBe(true);
  expect(within(dialog).getByText("許可するアプリを選んでください。")).toBeTruthy();
  await click(within(dialog).getByRole("checkbox", { name: /batchアプリ/ }));
  await click(within(dialog).getByRole("checkbox", { name: /apiアプリ/ }));
  // 空白の入ったIDは、別の引数になってしまうので選べない。
  expect(within(dialog).queryByRole("checkbox", { name: /--allow-app/ })).toBeNull();
  await click(button(dialog, "Codex (config.toml)"));
  expect(within(dialog).getByLabelText("設定の文").textContent).toContain(
    'args = ["mcp", "--read-only", "--allow-app", "api", "--allow-app", "batch"]',
  );
  await click(button(dialog, "Antigravity CLI"));
  expect(within(dialog).getByLabelText("設定の文").textContent).toBe(
    `agy mcp add java-process-manager -- "${path}" mcp --read-only --allow-app api --allow-app batch`,
  );
  await click(button(dialog, "Antigravity (mcp_config.json)"));
  expect(within(dialog).getByText(/View raw config/)).toBeTruthy();

  // 登録が消えたアプリは含めない。
  data = { ...data, apps: data.apps.filter((item) => item.id === "admin") };
  await advance(2000);
  expect(copy.disabled).toBe(true);

  await click(button(dialog, "すべて"));
  writeText.mockRejectedValueOnce(new Error("denied"));
  await click(copy);
  expect(within(dialog).getByRole("status").textContent).toContain("コピーできませんでした");
  vi.unstubAllGlobals();
});

test("MCPの実行ファイルが見つからなければ、理由を示してコピーさせない", async () => {
  handlers.mcp_server_path = () => {
    throw { code: "cli_not_found", message: "java-manager.exe が見つかりません" };
  };
  await open();
  await click(screen.getByRole("button", { name: "MCP接続…" }));
  const dialog = screen.getByRole("dialog");
  expect(within(dialog).getByRole("alert").textContent).toContain("見つかりません");
  expect(button(dialog, "コピー").disabled).toBe(true);
});

test("トレイで失敗した停止の理由を表示し、画面から強制終了できる", async () => {
  data.trayErrors = { api: { code: "stop_timeout", message: "トレイから停止できませんでした" } };
  handlers.stop_app = () => {
    data = { ...data, apps: [app("api")], trayErrors: {} };
  };
  await open();
  expect(within(row("apiアプリ")).getByRole("alert").textContent).toContain("トレイから停止できませんでした");
  await click(button(row("apiアプリ"), "強制終了"));
  expect(calls("stop_app")).toEqual([["stop_app", { id: "api", force: true }]]);
  expect(screen.queryByRole("alert")).toBeNull();
});

test("外部起動は、確認してから起動時刻を添えて強制終了する", async () => {
  await open();
  const external = screen.getByRole("region", { name: /そのほかのJava/ });
  expect(within(external).getByText(/外部起動のJavaの標準出力と標準エラーは取得できません/)).toBeTruthy();
  await click(button(external, "強制終了…"));
  const dialog = screen.getByRole("dialog");
  expect(dialog.textContent).toContain("9032");
  expect(dialog.textContent).toContain("idea64.exe -Xmx2g");
  await click(button(dialog, "キャンセル"));
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(calls("stop_external")).toHaveLength(0);

  handlers.stop_external = () => {
    throw { code: "process_not_found", message: "もうありません" };
  };
  await click(button(external, "強制終了…"));
  await click(button(screen.getByRole("dialog"), "強制終了"));
  expect(calls("stop_external")[0][1]).toEqual({ pid: 9032, startedAt: idea.startedAt });
  expect(within(external).getByRole("alert").textContent).toContain("もうありません");
});

test("実行中のJavaに名前を付け、空にすると外す", async () => {
  await open();
  // 止まっているアプリには、名前を付ける相手がいない。
  expect(within(row("adminアプリ")).queryByRole("button", { name: /名前を付ける/ })).toBeNull();
  await click(button(row("apiアプリ"), "apiアプリに名前を付ける"));
  let dialog = screen.getByRole("dialog", { name: "apiアプリ（PID 100）の名前" });
  expect(within(dialog).getByText(/設定の「表示名」/)).toBeTruthy();
  expect(within(dialog).queryByRole("button", { name: "名前を外す" })).toBeNull();
  await click(button(dialog, "キャンセル"));

  handlers.set_process_name = ({ name }) => {
    if (name === "だめ") throw { code: "process_not_found", message: "見つかりません" };
    data = { ...data, external: [{ ...idea, displayName: name as string | null }] };
    return {};
  };
  const input = () => within(dialog).getByLabelText<HTMLInputElement>("名前");
  await click(screen.getByRole("button", { name: "idea64.exeに名前を付ける" }));
  dialog = screen.getByRole("dialog", { name: "idea64.exe（PID 9032）の名前" });
  fireEvent.change(input(), { target: { value: "だめ" } });
  await click(button(dialog, "保存"));
  expect(within(dialog).getByRole("alert").textContent).toBe("見つかりません");
  fireEvent.change(input(), { target: { value: " 開発用IDE " } });
  await click(button(dialog, "保存"));
  expect(calls("set_process_name").at(-1)?.[1]).toEqual({ pid: 9032, name: "開発用IDE" });
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(screen.getByText("開発用IDE")).toBeTruthy();

  await click(screen.getByRole("button", { name: "開発用IDEに名前を付ける" }));
  dialog = screen.getByRole("dialog");
  expect(input().value).toBe("開発用IDE");
  await click(button(dialog, "名前を外す"));
  expect(calls("set_process_name").at(-1)?.[1]).toEqual({ pid: 9032, name: null });
  expect(screen.getByText("idea64.exe")).toBeTruthy();
});

test("待ち受けポートと登録したURLを、行を選ばずにブラウザで開く", async () => {
  const openUrls = [{ name: "Swagger UI", url: "/swagger-ui.html" }, { url: "https://localhost:8443/admin" }];
  data.apps = [app("api", { ...running, ports: [5005, 8080, 8443], configuredPorts: [8080], openUrls }), app("admin", { openUrls })];
  data.external = [{ ...idea, ports: [63342] }];
  await open();
  const opened = () => calls("open_url").map(([, args]) => (args as { url: string }).url);
  const api = row("apiアプリ");
  await click(button(api, "8080"));
  await click(button(api, "8443"));
  await click(button(api, "Swagger UI ↗"));
  await click(button(api, "https://localhost:8443/admin ↗"));
  await click(screen.getByRole("button", { name: "63342" }));
  expect(opened()).toEqual([
    "http://127.0.0.1:8080/", "https://localhost:8443/admin", "http://127.0.0.1:8080/swagger-ui.html",
    "https://localhost:8443/admin", "http://127.0.0.1:63342/",
  ]);
  expect(api.className).not.toContain("selected");
  // 止まっているアプリのURLは開けないので、出さない。
  expect(within(row("adminアプリ")).queryByText(/Swagger UI/)).toBeNull();

  handlers.open_url = () => { throw { code: "open_url", message: "既定のブラウザで開けませんでした" }; };
  await click(button(api, "8080"));
  expect(within(api).getByRole("alert").textContent).toBe("既定のブラウザで開けませんでした");
  data = { ...data, apps: [app("api", { ...running, ports: [], openUrls })] };
  await advance(2000);
  expect(button(row("apiアプリ"), "Swagger UI ↗").disabled).toBe(true);
  expect(button(row("apiアプリ"), "https://localhost:8443/admin ↗").disabled).toBe(false);
});

test("ブラウザで開くURLを設定する", async () => {
  handlers.app_settings = () => ({
    revision: "r1", config: { ...formData, openUrls: [{ url: "/old" }] }, protectedEnv: [], configError: null,
  });
  handlers.save_app_settings = () => ({ saved: true, warnings: [] });
  await open();
  await click(button(row("apiアプリ"), "設定"));
  const dialog = screen.getByRole("dialog");
  await click(within(dialog).getByText("ブラウザで開くURL（任意）"));
  await click(button(dialog, "URLを追加"));
  fireEvent.change(within(dialog).getByLabelText("URLの名前 2"), { target: { value: "Swagger UI" } });
  fireEvent.change(within(dialog).getByLabelText("開くURL 2"), { target: { value: " /swagger-ui.html " } });
  await click(button(dialog, "URLを追加"));
  await click(button(dialog, "開くURL 1 を削除"));
  await click(button(dialog, "保存"));
  expect(calls("save_app_settings")[0][1]).toMatchObject({
    draft: { config: { openUrls: [{ name: "Swagger UI", url: "/swagger-ui.html" }] } },
  });
});

test("外部起動のJavaを読み取って登録し、伏せた値が残っていれば保存しない", async () => {
  const java = { ...idea, pid: 500, name: "java.exe", displayName: "受注API", command: "java.exe -jar api.jar" };
  data.external = [idea, java, { ...java, pid: 501, displayName: "読めない", command: null }];
  handlers.app_settings = () => ({
    revision: "r1", config: { ...formData, id: "", name: null, jar: null, workingDirectory: "" }, protectedEnv: [], configError: null,
  });
  handlers.save_app_settings = () => ({ saved: true, warnings: [] });
  let gone = true;
  handlers.import_process = () => {
    if (gone) throw { code: "import_failed", message: "確認したJavaプロセスはもうありません" };
    return {
      jdk: "C:\\jdk-21", workingDirectory: "C:\\work\\orders", jar: "target\\api-1.0.jar", classpath: [], mainClass: null,
      jvmOptions: ["-Xmx1g", "-Ddb.password=***"], args: ["--trace"], ports: [8081],
      masked: ["-Ddb.password=***"], removed: ["-Xdebug"], missingClasspath: [], argumentFiles: [], module: null,
    };
  };
  await open();
  const register = (name: string) => button(screen.getByText(name).closest("tr") as HTMLElement, "登録…");
  expect(register("idea64.exe").disabled).toBe(true);
  expect(register("読めない").disabled).toBe(true);
  expect(register("読めない").title).toMatch(/読めない/);

  await click(register("受注API"));
  expect(screen.getByRole("alert").textContent).toBe("確認したJavaプロセスはもうありません");
  expect(screen.queryByRole("dialog")).toBeNull();
  gone = false;
  await click(register("受注API"));
  expect(calls("import_process").at(-1)?.[1]).toEqual({ pid: 500, startedAt: idea.startedAt });
  const dialog = screen.getByRole("dialog", { name: "アプリを追加" });
  const value = (label: string) => within(dialog).getByLabelText<HTMLInputElement>(label).value;
  // 「api」は登録済みなので、番号を付ける。
  expect([value("アプリID"), value("表示名"), value("作業フォルダ"), value("予定TCPポート")])
    .toEqual(["api-2", "受注API", "C:\\work\\orders", "8081"]);
  const notes = within(dialog).getByRole("region", { name: "取り込みの確認" });
  expect(notes.textContent).toContain("-Ddb.password=***");
  expect(notes.textContent).toContain("-Xdebug");
  expect(calls("inspect_git")[0][1]).toEqual({ path: "C:\\work\\orders" });

  await click(button(dialog, "保存"));
  expect(within(dialog).getByRole("alert").textContent).toMatch(/JVMオプション 2$/);
  expect(calls("save_app_settings")).toHaveLength(0);
  await click(button(dialog, "JVMオプション 2 を削除"));
  await click(button(dialog, "保存"));
  const { draft } = calls("save_app_settings")[0][1] as { draft: { originalId: null; config: AppSettings } };
  expect(draft.originalId).toBeNull();
  expect(draft.config).toMatchObject({
    id: "api-2", name: "受注API", jdk: "C:\\jdk-21", jar: "target\\api-1.0.jar", mainClass: null,
    jvmOptions: ["-Xmx1g"], args: ["--trace"], ports: [8081],
  });
  expect(screen.queryByRole("dialog")).toBeNull();
});

test("ログを追尾し、出力種別と起動履歴を切り替えて表示中の内容を保存する", async () => {
  handlers.log_runs = () => [
    { id: "latest", startedAt: "2026-12-28T03:00:00Z" },
    { id: "older", startedAt: "2026-12-27T03:00:00Z" },
  ];
  handlers.log_page = (args) => logResponse(`${args.run} ${args.stream}`, args, 20);
  handlers.save_log_text = () => true;
  await open();
  await click(button(row("apiアプリ"), "ログ"));
  const dialog = screen.getByRole("dialog", { name: "apiアプリのコンソールログ" });
  expect(within(dialog).getByText("latest stdout")).toBeTruthy();
  await advance(1000);
  expect(calls("log_page")).toHaveLength(2);
  await click(button(dialog, "標準エラー (stderr)"));
  expect(within(dialog).getByText("latest stderr")).toBeTruthy();
  fireEvent.change(within(dialog).getByLabelText("起動履歴"), { target: { value: "older" } });
  await advance(0);
  expect(within(dialog).getByText("older stderr")).toBeTruthy();
  await click(button(dialog, "表示を保存…"));
  expect(calls("save_log_text")).toEqual([["save_log_text", { text: "older stderr" }]]);
  expect(within(dialog).getByRole("status").textContent).toContain("保存しました");
  await click(button(dialog, "閉じる"));
  expect(screen.queryByRole("dialog")).toBeNull();
});

test("切断したら最後の一覧を残して操作を止め、再接続で戻る", async () => {
  await open();
  daemon = false;
  await advance(2000);
  expect(screen.getByRole("status").textContent).toBe("未接続");
  expect(screen.getByText(/最新ではありません/).textContent).toContain(notRunning.message);
  expect(button(row("apiアプリ"), "停止").disabled).toBe(true);
  await advance(10_000);
  expect(calls("connect_backend")).toHaveLength(1);

  await click(screen.getByRole("button", { name: "再接続" }));
  expect(screen.getByRole("status").textContent).toBe("バックエンド接続済み");
  expect(screen.queryByText(/最新ではありません/)).toBeNull();
  expect(button(row("apiアプリ"), "停止").disabled).toBe(false);
});

test("最初の接続に失敗しても、理由と再接続を示す", async () => {
  handlers.connect_backend = () => {
    throw { code: "daemon_not_found", message: "実行ファイルが見つかりません" };
  };
  await open();
  expect(screen.getByRole("status").textContent).toBe("未接続");
  expect(screen.getByText(/実行ファイルが見つかりません/)).toBeTruthy();
  // CLIなどが常駐プロセスを起動したら、自動でつながる。
  daemon = true;
  await advance(2000);
  expect(screen.getByRole("status").textContent).toBe("バックエンド接続済み");
});

test("設定の誤りを示し、起動させない", async () => {
  data = {
    ...data,
    apps: [app("admin", { configError: "jarが見つかりません" })],
    configError: "idのない登録が1件あります",
  };
  await open();
  expect(within(row("adminアプリ")).getByText("設定エラー")).toBeTruthy();
  expect(within(row("adminアプリ")).getByText("jarが見つかりません")).toBeTruthy();
  expect(button(row("adminアプリ"), "起動").disabled).toBe(true);
  expect(screen.getByText("idのない登録が1件あります")).toBeTruthy();
});

test("何もないときは、登録の場所を案内する", async () => {
  data = { ...data, apps: [], external: [], unreadableCount: 0 };
  await open();
  expect(screen.getByText("C:\\config\\apps.json")).toBeTruthy();
  expect(screen.getByText("ほかに動いているJavaはありません")).toBeTruthy();
});
