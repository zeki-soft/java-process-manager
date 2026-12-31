import type { AppOverview, OpenUrl } from "./backend";

const THIS_PC = "http://127.0.0.1";
const isPath = ({ url }: OpenUrl) => url.startsWith("/");

function portOf(url: string): number | null {
  if (!URL.canParse(url)) return null;
  const { port, protocol } = new URL(url);
  return port ? Number(port) : protocol === "https:" ? 443 : 80;
}

/** ポートを押したときに開くURL。同じポートのURLを登録していれば、それを使う。 */
export function portUrl(port: number, links: OpenUrl[] = []): string {
  return links.find((link) => !isPath(link) && portOf(link.url) === port)?.url ?? `${THIS_PC}:${port}/`;
}

/** 登録したURLの開く先。パスだけで、待ち受け中のポートがまだなければ `null`。 */
export function linkUrl(link: OpenUrl, { ports, configuredPorts }: Pick<AppOverview, "ports" | "configuredPorts">): string | null {
  if (!isPath(link)) return link.url;
  if (!ports || ports.length === 0) return null;
  // デバッガーなどのポートも混じるので、予定したポートを優先する。
  const port = configuredPorts?.find((configured) => ports.includes(configured)) ?? Math.min(...ports);
  return `${THIS_PC}:${port}${link.url}`;
}

/** 空の行を除き、前後の空白を取る。 */
export function toOpenUrls(rows: OpenUrl[]): OpenUrl[] {
  return rows
    .map(({ name, url }) => ({ name: name?.trim() || null, url: url.trim() }))
    .filter(({ name, url }) => name || url);
}
