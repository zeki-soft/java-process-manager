import { useEffect, useState } from "react";
import { backendStatus, connectBackend, type DaemonInfo, errorMessage } from "./backend";

const POLL_INTERVAL_MS = 2000;

type Connection =
  | { state: "connecting" }
  | { state: "connected"; info: DaemonInfo }
  | { state: "disconnected"; reason: string };

const LABELS = {
  connecting: "接続中…",
  connected: "バックエンド接続済み",
  disconnected: "未接続",
} as const;

export default function App() {
  const [connection, setConnection] = useState<Connection>({ state: "connecting" });
  const { state } = connection;

  useEffect(() => {
    let active = true;
    let timer: ReturnType<typeof setTimeout> | undefined;

    const update = async (request: () => Promise<DaemonInfo>) => {
      let next: Connection;
      try {
        next = { state: "connected", info: await request() };
      } catch (error) {
        next = { state: "disconnected", reason: errorMessage(error) };
      }
      if (!active) return;
      setConnection(next);
      // 状態が変わるとこのeffectは作り直されるため、同じ状態が続く場合だけ次を予約する。
      if (next.state === state) schedule();
    };
    const schedule = () => {
      timer = setTimeout(() => update(backendStatus), POLL_INTERVAL_MS);
    };

    // 自動起動を伴う接続は、起動時と再接続の時だけ行う。
    if (state === "connecting") void update(connectBackend);
    else schedule();

    return () => {
      active = false;
      clearTimeout(timer);
    };
  }, [state]);

  return (
    <main>
      <h1>Java Process Manager</h1>
      <section className="card">
        <p role="status" className={`status ${state}`}>
          {LABELS[state]}
        </p>
        {connection.state === "connected" && (
          <dl>
            <dt>バージョン</dt>
            <dd>{connection.info.version}</dd>
            <dt>PID</dt>
            <dd>{connection.info.pid}</dd>
          </dl>
        )}
        {connection.state === "disconnected" && (
          <>
            <p className="reason">{connection.reason}</p>
            <button type="button" onClick={() => setConnection({ state: "connecting" })}>
              再接続
            </button>
          </>
        )}
      </section>
    </main>
  );
}
