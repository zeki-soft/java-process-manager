import { useCallback, useEffect, useRef, useState } from "react";
import { type BackendError, connectBackend, fetchOverview, type Overview, toBackendError } from "./backend";
import { NO_LOAD, trackLoad } from "./usage";

const POLL_INTERVAL_MS = 2000;

export type Connection =
  | { state: "connecting" }
  | { state: "connected" }
  | { state: "disconnected"; error: BackendError };

/** 一覧を定期的に読む。失敗しても、最後に読めた一覧は残す。 */
export function useOverview() {
  const [overview, setOverview] = useState<Overview | null>(null);
  const [load, setLoad] = useState(NO_LOAD);
  const [updatedAt, setUpdatedAt] = useState<Date | null>(null);
  const [connection, setConnection] = useState<Connection>({ state: "connecting" });
  // 後から始めた読み込みだけを採用し、遅れて届いた古い結果で表示を戻さない。
  const latest = useRef(0);
  const connecting = useRef(false);

  const read = useCallback(async (request: () => Promise<Overview | null>) => {
    const id = ++latest.current;
    try {
      const next = await request();
      if (id !== latest.current || !next) return;
      const now = new Date();
      setOverview(next);
      setLoad((last) => trackLoad(last, next, now.getTime()));
      setUpdatedAt(now);
      setConnection({ state: "connected" });
    } catch (error) {
      if (id !== latest.current) return;
      setConnection({ state: "disconnected", error: toBackendError(error) });
    }
  }, []);

  const refresh = useCallback(() => read(fetchOverview), [read]);

  /** 常駐プロセスを起動してよいのは、画面を開いたときと「再接続」だけ。 */
  const connect = useCallback(async () => {
    connecting.current = true;
    setConnection({ state: "connecting" });
    await read(async () => {
      await connectBackend();
      return fetchOverview();
    });
    connecting.current = false;
  }, [read]);

  useEffect(() => {
    let active = true;
    let timer: ReturnType<typeof setTimeout>;
    const poll = async () => {
      // 起動を待っている間に読むと、「未接続」で上書きしてしまう。
      if (!connecting.current) await refresh();
      if (active) timer = setTimeout(poll, POLL_INTERVAL_MS);
    };
    void connect();
    timer = setTimeout(poll, POLL_INTERVAL_MS);
    // 画面を開き直したら、次の更新を待たずに読む。
    const onFocus = () => { if (!connecting.current) void refresh(); };
    window.addEventListener("focus", onFocus);
    return () => {
      window.removeEventListener("focus", onFocus);
      active = false;
      latest.current++;
      clearTimeout(timer);
    };
  }, [connect, refresh]);

  return { overview, load, updatedAt, connection, refresh, connect };
}
