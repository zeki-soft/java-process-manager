import { expect, test } from "vitest";
import { mcpSnippet } from "./mcpSetup";

const path = "C:\\Users\\a b\\Java Process Manager\\java-manager.exe";
const all = { readOnly: false, apps: null };
const limited = { readOnly: true, apps: ["my-app", "worker_1.x"] };

test("Claude Codeのコマンドは、空白のあるパスを囲み、どのフォルダでも使えるようにする", () => {
  expect(mcpSnippet("claude", path, all)).toBe(
    `claude mcp add --scope user java-process-manager -- "${path}" mcp`,
  );
  expect(mcpSnippet("claude", path, limited)).toBe(
    `claude mcp add --scope user java-process-manager -- "${path}" mcp --read-only --allow-app my-app --allow-app worker_1.x`,
  );
  expect(mcpSnippet("claude", "C:\\$a\\it's\\java-manager.exe", all)).toContain("'C:\\$a\\it''s\\java-manager.exe' mcp");
});

test(".mcp.jsonとconfig.tomlに、同じ引数を書く", () => {
  const args = ["mcp", "--read-only", "--allow-app", "my-app", "--allow-app", "worker_1.x"];
  expect(JSON.parse(mcpSnippet("claudeJson", path, limited)!)).toEqual({
    mcpServers: { "java-process-manager": { type: "stdio", command: path, args } },
  });
  expect(mcpSnippet("codex", path, limited)).toBe([
    "[mcp_servers.java-process-manager]",
    'command = "C:\\\\Users\\\\a b\\\\Java Process Manager\\\\java-manager.exe"',
    'args = ["mcp", "--read-only", "--allow-app", "my-app", "--allow-app", "worker_1.x"]',
  ].join("\n"));
});

test("許可するアプリが空なら、すべてを許可する文を出さない", () => {
  for (const client of ["claude", "claudeJson", "codex"] as const) {
    expect(mcpSnippet(client, path, { readOnly: false, apps: [] })).toBeNull();
  }
});
