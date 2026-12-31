import { type ReactNode, useState } from "react";
import { type OpenUrl, openUrl, toBackendError } from "./backend";
import { formatPorts } from "./format";
import { portUrl } from "./quickOpen";

/** 既定のブラウザで開くボタン。`url` がなければ押せない。 */
export function OpenLink({ url, className, children }: { url: string | null; className?: string; children: ReactNode }) {
  const [error, setError] = useState<string | null>(null);
  const open = async (target: string) => {
    setError(null);
    try {
      await openUrl(target);
    } catch (error) {
      setError(toBackendError(error).message);
    }
  };
  return (
    // 行を選ぶ操作にしない。
    <span onClick={(event) => event.stopPropagation()}>
      <button
        type="button"
        className={className ? `open-link ${className}` : "open-link"}
        disabled={url === null}
        title={url === null ? "待ち受けが始まると開けます" : `ブラウザで開く: ${url}`}
        onClick={() => url !== null && void open(url)}
      >
        {children}
      </button>
      {error && <small role="alert" className="open-error">{error}</small>}
    </span>
  );
}

/** 待ち受け中のポート。押すとブラウザで開く。 */
export function PortLinks({ ports, links }: { ports: number[] | null; links?: OpenUrl[] }) {
  if (ports === null || ports.length === 0) return formatPorts(ports);
  return (
    <div className="port-links">
      {ports.map((port) => <OpenLink key={port} url={portUrl(port, links)}>{port}</OpenLink>)}
    </div>
  );
}
