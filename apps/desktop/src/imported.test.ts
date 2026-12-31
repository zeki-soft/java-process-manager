import { expect, test } from "vitest";
import type { Imported } from "./backend";
import { importNotes, suggestId } from "./imported";

const imported = (fields: Partial<Imported>): Imported => ({
  jdk: null, workingDirectory: null, jar: null, classpath: [], mainClass: null, jvmOptions: [], args: [],
  ports: [], masked: [], removed: [], missingClasspath: [], argumentFiles: [], module: null, ...fields,
});

test.each([
  [{ jar: "C:\\work\\target\\my-api-1.2.0-SNAPSHOT.jar" }, "my-api"],
  [{ jar: "build/libs/app-2fa.jar" }, "app-2fa"],
  [{ jar: "受注 api.jar" }, "api"],
  [{ jar: "受注.jar" }, "app"],
  [{ mainClass: "com.example.OrderApp$Main" }, "Main"],
  [{ mainClass: "src/Wait.java" }, "Wait"],
  [{ module: "shop/com.example.Shop" }, "Shop"],
  [{}, "app"],
])("%jから、使えるアプリIDを作る", (fields, id) => {
  expect(suggestId(imported(fields), [])).toBe(id);
});

test("使われているIDには、大文字小文字の違いを無視して番号を付ける", () => {
  expect(suggestId(imported({ jar: "api.jar" }), ["API", "api-2"])).toBe("api-3");
  const long = "a".repeat(80);
  expect(suggestId(imported({ jar: `${long}.jar` }), [long.slice(0, 64)])).toBe(`${"a".repeat(62)}-2`);
});

test("取り込めなかったものがあるときだけ、その注意を加える", () => {
  expect(importNotes(imported({}))).toHaveLength(2);
  const notes = importNotes(imported({
    masked: ["--password ***"], removed: ["-Xdebug"], missingClasspath: ["resources"], argumentFiles: ["@args"], module: "m/Main",
  })).flatMap(({ values }) => values ?? []);
  expect(notes.sort()).toEqual(["--password ***", "-Xdebug", "@args", "m/Main", "resources"]);
});
