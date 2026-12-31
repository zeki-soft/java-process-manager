import { useEffect, useRef, useState } from "react";
import { type AppOverview, mcpServerPath, toBackendError } from "./backend";
import { isValidAppId, type McpClient, mcpSnippet } from "./mcpSetup";

const CLIENTS: { id: McpClient; label: string; guide: string }[] = [
  {
    id: "claude",
    label: "Claude Code",
    guide: "PowerShellかコマンドプロンプトで実行します。どのフォルダのClaude Codeからも使えます。入れ直すときは、先に claude mcp remove --scope user java-process-manager を実行してください。",
  },
  {
    id: "claudeJson",
    label: "Claude Code (.mcp.json)",
    guide: "使いたいプロジェクトの直下の .mcp.json に書きます。このPCのパスが入るので、共有するリポジトリには入れないでください。",
  },
  {
    id: "codex",
    label: "Codex (config.toml)",
    guide: "%USERPROFILE%\\.codex\\config.toml に追加します。",
  },
  {
    id: "antigravity",
    label: "Antigravity CLI",
    guide: "PowerShellかコマンドプロンプトで実行します。どのフォルダでも使えます。入れ直すときも、同じように実行してください。",
  },
  {
    id: "antigravityJson",
    label: "Antigravity (mcp_config.json)",
    guide: "%USERPROFILE%\\.gemini\\config\\mcp_config.json に書きます。IDEでは、エージェント画面の「…」→ MCP Servers → Manage MCP Servers → View raw config で開けます。ほかのサーバーがあるときは、mcpServers の中に足してください。",
  },
];

type Props = {
  apps: AppOverview[];
  onClose: () => void;
};

export function McpDialog({ apps: listed, onClose }: Props) {
  // 空白などが入ったIDは、設定の文では別の引数になってしまう。
  const apps = listed.filter((app) => isValidAppId(app.id));
  const dialog = useRef<HTMLDialogElement>(null);
  const [path, setPath] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [readOnly, setReadOnly] = useState(false);
  const [limited, setLimited] = useState(false);
  const [chosen, setChosen] = useState<string[]>([]);
  const [client, setClient] = useState(CLIENTS[0]);
  /** 結果と、そのときの文。選び直したら、前の結果を示さない。 */
  const [copied, setCopied] = useState<{ text: string; message: string } | null>(null);

  useEffect(() => { dialog.current?.showModal(); }, []);
  useEffect(() => {
    let active = true;
    mcpServerPath().then(
      (value) => { if (active) setPath(value); },
      (reason) => { if (active) setError(toBackendError(reason).message); },
    );
    return () => { active = false; };
  }, []);

  // 開いている間に登録が消えたアプリは含めない。
  const allowed = limited ? apps.map((app) => app.id).filter((id) => chosen.includes(id)) : null;
  const snippet = path === null ? null : mcpSnippet(client.id, path, { readOnly, apps: allowed });

  const copy = async (text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      setCopied({ text, message: "コピーしました。" });
    } catch {
      setCopied({ text, message: "コピーできませんでした。上の文を選んでコピーしてください。" });
    }
  };

  return (
    <dialog className="mcp-dialog" ref={dialog} aria-labelledby="mcp-title" onClose={onClose}>
      <header className="dialog-header">
        <h2 id="mcp-title">MCPの接続設定</h2>
        <button type="button" onClick={() => dialog.current?.close()}>閉じる</button>
      </header>
      <div className="dialog-body">
        <p>Claude Code、Codex、Antigravityから、このツールのアプリを調べたり操作したりするための設定です。</p>
        <div className="mcp-option">
          <span>できること</span>
          <div className="segmented" role="group" aria-label="できること">
            <button type="button" aria-pressed={!readOnly} onClick={() => setReadOnly(false)}>参照と操作</button>
            <button type="button" aria-pressed={readOnly} onClick={() => setReadOnly(true)}>参照だけ</button>
          </div>
        </div>
        <div className="mcp-option">
          <span>対象アプリ</span>
          <div className="segmented" role="group" aria-label="対象アプリ">
            <button type="button" aria-pressed={!limited} onClick={() => setLimited(false)}>すべて</button>
            <button type="button" aria-pressed={limited} onClick={() => setLimited(true)}>選んだアプリだけ</button>
          </div>
        </div>
        {limited && (
          <div className="mcp-apps" role="group" aria-label="許可するアプリ">
            {apps.length === 0 && <p>選べるアプリがありません。</p>}
            {apps.map((app) => (
              <label key={app.id}>
                <input
                  type="checkbox"
                  checked={chosen.includes(app.id)}
                  onChange={(event) => setChosen(event.target.checked
                    ? [...chosen, app.id]
                    : chosen.filter((id) => id !== app.id))}
                />
                {app.name} <small>{app.id}</small>
              </label>
            ))}
          </div>
        )}
        <div className="segmented mcp-clients" role="group" aria-label="設定の形式">
          {CLIENTS.map((item) => (
            <button key={item.id} type="button" aria-pressed={client.id === item.id} onClick={() => setClient(item)}>
              {item.label}
            </button>
          ))}
        </div>
        <p className="footnote">{client.guide}</p>
        {error ? (
          <p className="warning" role="alert">{error}</p>
        ) : snippet !== null ? (
          <pre className="mcp-snippet" aria-label="設定の文" tabIndex={0}>{snippet}</pre>
        ) : (
          <p className="mcp-snippet empty">{path === null ? "読み込み中…" : "許可するアプリを選んでください。"}</p>
        )}
      </div>
      <div className="dialog-footer">
        {copied && copied.text === snippet && <span role="status">{copied.message}</span>}
        <button
          type="button"
          className="btn-primary"
          disabled={snippet === null}
          onClick={() => { if (snippet !== null) void copy(snippet); }}
        >
          コピー
        </button>
      </div>
    </dialog>
  );
}
