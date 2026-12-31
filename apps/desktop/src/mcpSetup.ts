/** 設定を入れる先。 */
export type McpClient = "claude" | "claudeJson" | "codex" | "antigravity" | "antigravityJson";

export type McpOptions = {
  readOnly: boolean;
  /** 許可するアプリのID。`null` はすべて。 */
  apps: string[] | null;
};

const NAME = "java-process-manager";

/** 使えるIDか。`apps.json` を直接編集すると、空白や記号の入ったIDも一覧に出る。 */
export const isValidAppId = (id: string) => /^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$/.test(id);

/**
 * MCPクライアントに入れる設定の文。許可するアプリが空なら `null`。
 * `--allow-app` を付けずに出すと、すべてのアプリを許可してしまう。
 */
export function mcpSnippet(client: McpClient, path: string, { readOnly, apps }: McpOptions): string | null {
  if (apps?.length === 0) return null;
  const args = ["mcp", ...(readOnly ? ["--read-only"] : []), ...(apps ?? []).flatMap((id) => ["--allow-app", id])];
  switch (client) {
    case "claude":
      // 使えるアプリIDは半角英数字と - _ . だけなので、引用符は要らない。
      return `claude mcp add --scope user ${NAME} -- ${quote(path)} ${args.join(" ")}`;
    case "claudeJson":
      return JSON.stringify({ mcpServers: { [NAME]: { type: "stdio", command: path, args } } }, null, 2);
    case "antigravity":
      return `agy mcp add ${NAME} -- ${quote(path)} ${args.join(" ")}`;
    case "antigravityJson":
      return JSON.stringify({ mcpServers: { [NAME]: { command: path, args } } }, null, 2);
    case "codex":
      // TOMLの文字列は、JSONと同じ書き方でよい。
      return `[mcp_servers.${NAME}]\ncommand = ${JSON.stringify(path)}\nargs = [${args.map((arg) => JSON.stringify(arg)).join(", ")}]`;
  }
}

/** 二重引用符ならコマンドプロンプトでも使える。PowerShellが展開する文字があるときだけ変える。 */
function quote(path: string): string {
  return /[$`“”„]/.test(path) ? `'${path.replace(/['‘’‚‛]/g, "$&$&")}'` : `"${path}"`;
}
