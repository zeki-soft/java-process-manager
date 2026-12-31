import { useEffect, useRef, useState } from "react";
import { type InstalledJdk, installedJdks } from "./backend";

const AUTO = "JAVA_HOME または PATH";
/** パスには使えない文字を含めて、候補と区別する。 */
const OTHER = "?";

const normalize = (path: string) => path.trim().replaceAll("/", "\\").replace(/\\+$/, "").toLowerCase();
const describe = (jdk: InstalledJdk) =>
  `${jdk.jre ? "JRE" : "JDK"}${jdk.version ? ` ${jdk.version}` : "（版不明）"} — ${jdk.path}${jdk.javaHome ? "（JAVA_HOME）" : ""}`;

type Props = { value: string; onChange: (value: string) => void; browse: () => void };

/** 見つかったJDKから選ぶ。パスは、いつでも直接書き換えられる。 */
export function JdkField({ value, onChange, browse }: Props) {
  const input = useRef<HTMLInputElement>(null);
  const [jdks, setJdks] = useState<InstalledJdk[]>([]);
  /** 「一覧にないフォルダ」を選び、まだ入力していない。 */
  const [typing, setTyping] = useState(false);

  useEffect(() => {
    let active = true;
    // 見つけられなくても、パスの入力はできる。
    installedJdks().then((found) => { if (active) setJdks(found); }, () => {});
    return () => { active = false; };
  }, []);

  const known = jdks.find((jdk) => normalize(jdk.path) === normalize(value));
  const selected = typing ? OTHER : known ? known.path : value.trim() ? OTHER : "";
  const change = (next: string) => {
    setTyping(false);
    onChange(next);
  };

  return (
    <>
      <label>JDK
        <select value={selected} onChange={(event) => {
          if (event.target.value === OTHER) {
            setTyping(true);
            input.current?.focus();
          } else {
            change(event.target.value);
          }
        }}>
          <option value="">自動（{AUTO}）</option>
          {jdks.map((jdk) => <option key={jdk.path} value={jdk.path}>{describe(jdk)}</option>)}
          <option value={OTHER}>一覧にないフォルダ（下の欄で指定）</option>
        </select>
      </label>
      <div className="settings-path">
        <label>JDKのフォルダ
          <input ref={input} value={value} placeholder={AUTO} onChange={(event) => change(event.target.value)} />
        </label>
        <button type="button" aria-label="JDKのフォルダを選択" onClick={() => {
          setTyping(false);
          browse();
        }}>参照…</button>
      </div>
    </>
  );
}
