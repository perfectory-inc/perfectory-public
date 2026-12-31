// Who asked, for the Workers of this stack: each imports it, and the upload writes it into the module in the import's
// place (a script's content is one file).

/** The visitor's address: the one CloudFront names (ip:port) when the request came from Amazon's network
 * (request.cf.asn, which Cloudflare sets and no client can), else the address that connected; behind the front door
 * every request connects from CloudFront (edge-worker visitorAddress). */
export function visitorAddress(request, env) {
  const viewer = env.VIEWER_ADDRESS_HEADER ? request.headers.get(env.VIEWER_ADDRESS_HEADER) : null;
  if (viewer !== null && String(request.cf?.asn) === env.VIEWER_ADDRESS_ASN) {
    const address = viewer.slice(0, Math.max(0, viewer.lastIndexOf(":")));
    if (/^[0-9a-fA-F:.]+$/.test(address)) return address;
  }
  return request.headers.get("cf-connecting-ip") ?? "unknown";
}

/** The counter an address's requests share: an IPv4 address whole, an IPv6 address by its subscriber's /64
 * (r2-connections visitor_rate_limit ipv6_prefix_bits; edge-worker visitorKey). */
export function visitorKey(address) {
  if (!address.includes(":")) return address;
  const [head, tail] = address.toLowerCase().split("::");
  const left = head.split(":").filter(Boolean);
  const right = (tail ?? "").split(":").filter(Boolean);
  const groups = [...left, ...new Array(Math.max(0, 8 - left.length - right.length)).fill("0"), ...right];
  return `${groups.slice(0, 4).map((group) => group.replace(/^0+(?=.)/, "")).join(":")}::/64`;
}
