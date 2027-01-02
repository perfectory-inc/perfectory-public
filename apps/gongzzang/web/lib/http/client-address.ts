import { isIP, isIPv6 } from "node:net";
import { env } from "@/lib/env";

/**
 * 요청을 보낸 주소 — 속도 제한 열쇠. 호출자가 고를 수 있는 값은 쓰지 않는다.
 *
 * - IPv6 는 앞 64비트까지만: 한 집이 `/64` 를 통째로 받아 요청마다 다른 주소를 쓸 수 있다.
 * - 앞문(CloudFront)이 손님 주소를 적는 머리글(`VIEWER_ADDRESS_HEADER`, `ip:port`)이 정해져 있으면 그것을 본다:
 *   마지막 항목은 앞문의 주소라 모두가 한 열쇠를 나눈다. 앞문은 호출자가 보낸 같은 이름을 제 값으로 덮어쓰고, 앞문을
 *   안 거친 요청은 Cloudflare 가 막는다(플랫폼 infra/identity-edge gongzzang-edge.tf).
 * - 그 밖: `X-Forwarded-For` 의 **마지막** 항목 — 바로 앞 프록시가 덧붙인 것이다. 첫 항목은 호출자가 보낸 글자
 *   그대로라 요청마다 새 열쇠를 고를 수 있었다(결함 W-2).
 */
export function clientAddress(headers: Headers): string {
  const viewer = env.VIEWER_ADDRESS_HEADER && headers.get(env.VIEWER_ADDRESS_HEADER);
  const named = viewer ? viewer.slice(0, viewer.lastIndexOf(":")) : "";
  if (isIP(named)) return network(named);
  const hops = headers.get("x-forwarded-for")?.split(",") ?? [];
  const nearest = hops[hops.length - 1]?.trim();
  return nearest ? network(nearest) : "unknown";
}

/** An IPv4 address as it is, also when it comes written as IPv6 (`::ffff:192.0.2.7`); an IPv6 address's `/64`. */
function network(address: string): string {
  if (!isIPv6(address)) return address;
  // The URL parser writes every spelling of an address one way; a zone (`%eth0`) is no part of it.
  const { hostname } = new URL(`http://[${address.replace(/%.*/, "")}]`);
  const [head = "", tail = ""] = hostname.slice(1, -1).split("::");
  const [left, right] = [head, tail].map((side) => (side ? side.split(":") : [])) as [
    string[],
    string[],
  ];
  const groups = [...left, ...Array(8 - left.length - right.length).fill("0"), ...right];
  if (/^(0:){5}ffff:/.test(groups.join(":"))) {
    const [high, low] = groups.slice(6).map((group) => Number.parseInt(group, 16)) as [
      number,
      number,
    ];
    return [high >> 8, high & 255, low >> 8, low & 255].join(".");
  }
  return `${groups.slice(0, 4).join(":")}::/64`;
}
