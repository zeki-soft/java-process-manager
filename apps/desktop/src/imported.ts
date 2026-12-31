import type { AppSettings, Imported } from "./backend";

const MASK = "***";
const MAX_ID = 64;
/** jarの名前の末尾に付く版。`-1.2.0-SNAPSHOT` など。 */
const JAR_VERSION = /-v?\d+(\.\d+)*([-.](snapshot|release|final|ga|m\d+|rc\d+))?$/i;

/** jarかメインクラスの名前から、使われていないアプリIDを作る。 */
export function suggestId({ jar, mainClass, module }: Imported, usedIds: string[]): string {
  const file = (path: string) => path.split(/[\\/]/).pop() ?? "";
  const source = jar
    ? file(jar).replace(/\.jar$/i, "").replace(JAR_VERSION, "")
    : (file(mainClass ?? module ?? "").replace(/\.java$/i, "").split(/[.$]/).pop() ?? "");
  const base = source
    .replace(/[^A-Za-z0-9_.-]+/g, "-")
    .replace(/^[^A-Za-z0-9]+|[^A-Za-z0-9]+$/g, "")
    .slice(0, MAX_ID) || "app";
  const used = new Set(usedIds.map((id) => id.toLowerCase()));
  let id = base;
  for (let number = 2; used.has(id.toLowerCase()); number++) {
    const suffix = `-${number}`;
    id = base.slice(0, MAX_ID - suffix.length) + suffix;
  }
  return id;
}

/** `values` は、該当する引数。 */
export type ImportNote = { text: string; values?: string[] };

/** 保存する前に、利用者に確かめてもらうこと。 */
export function importNotes({ masked, removed, missingClasspath, argumentFiles, module }: Imported): ImportNote[] {
  const notes: ImportNote[] = [];
  if (masked.length > 0) {
    notes.push({ text: `秘密らしい値を ${MASK} に伏せました。本来の値に直すか、引数を消して「機密値」の環境変数に移してください。`, values: masked });
  }
  if (argumentFiles.length > 0) {
    notes.push({ text: "引数ファイルの中身は取り込めません。書かれているクラスパスなどを入力してください。", values: argumentFiles });
  }
  if (module) {
    notes.push({ text: "モジュールでの起動は登録できません。jarか、クラスパスとメインクラスを入力してください。", values: [module] });
  }
  if (removed.length > 0) {
    notes.push({ text: "IDEやデバッガーのための引数を除きました。", values: removed });
  }
  if (missingClasspath.length > 0) {
    notes.push({ text: "見つからないクラスパスを除きました。", values: missingClasspath });
  }
  notes.push({ text: "環境変数は取り込めません。必要なら入力してください。" });
  notes.push({ text: "元のJavaは動いたままです。登録したアプリを起動する前に止めてください。" });
  return notes;
}

/** 伏せた値が残っている項目の名前。 */
export function maskedFields(config: AppSettings): string[] {
  const lists: [string, string[]][] = [
    ["クラスパス", config.classpath],
    ["JVMオプション", config.jvmOptions],
    ["アプリ引数", config.args],
  ];
  const single: [string, string | null][] = [["jarファイル", config.jar], ["メインクラス", config.mainClass]];
  return [
    ...single.filter(([, value]) => value?.includes(MASK)).map(([label]) => label),
    ...lists.flatMap(([label, values]) =>
      values.flatMap((value, index) => (value.includes(MASK) ? [`${label} ${index + 1}`] : []))),
  ];
}
