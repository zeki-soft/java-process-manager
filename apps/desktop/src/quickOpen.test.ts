import { expect, test } from "vitest";
import { linkUrl, portUrl, toOpenUrls } from "./quickOpen";

test("ポートは、同じポートの登録したURLがあればそれを開く", () => {
  const links = [{ url: "/docs" }, { url: "https://localhost:8443/admin" }, { url: "https://localhost/" }, { url: "http://[::1]" }];
  expect(portUrl(8080, links)).toBe("http://127.0.0.1:8080/");
  expect(portUrl(8443, links)).toBe("https://localhost:8443/admin");
  expect(portUrl(443, links)).toBe("https://localhost/");
  expect(portUrl(80, links)).toBe("http://[::1]");
  expect(portUrl(8080)).toBe("http://127.0.0.1:8080/");
});

test("パスだけのURLは、待ち受け中の予定ポートを優先して開く", () => {
  const docs = { url: "/docs?a=b#top" };
  expect(linkUrl(docs, { ports: [5005, 8081], configuredPorts: [8080, 8081] })).toBe("http://127.0.0.1:8081/docs?a=b#top");
  expect(linkUrl(docs, { ports: [9090, 8081], configuredPorts: [8080] })).toBe("http://127.0.0.1:8081/docs?a=b#top");
  expect(linkUrl(docs, { ports: [] })).toBeNull();
  expect(linkUrl(docs, { ports: null })).toBeNull();
  expect(linkUrl({ url: "https://localhost:8443/" }, { ports: [] })).toBe("https://localhost:8443/");
});

test("空の行を除いて保存する", () => {
  expect(toOpenUrls([{ name: " Swagger UI ", url: " /docs " }, { name: "", url: " " }, { name: null, url: "/" }, { name: "名前だけ", url: "" }]))
    .toEqual([{ name: "Swagger UI", url: "/docs" }, { name: null, url: "/" }, { name: "名前だけ", url: "" }]);
});
