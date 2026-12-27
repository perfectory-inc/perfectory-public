// Whose request it is and which counter it adds to, by the contract's visitor_rate_limit (r2-connections.contract.json),
// given as `policy`. Shared by the edge Workers (visitor.ts) and the API edge, which infra/identity-edge api-edge.tf
// uploads as one module with this file written into it: so this file imports nothing.

/// The visitor's address: the one the front door served when the request came from Amazon's network (the header
/// CloudFront adds, `ip:port`; `request.cf.asn` is Cloudflare's and no client sets it), else the address that connected.
/// That trusts any sender inside AWS (visitor_rate_limit.viewer_address_reason).
export function visitorAddress(request, policy) {
  const viewer = request.headers.get(policy.viewer_address_header);
  if (viewer !== null && request.cf?.asn === policy.viewer_address_asn) {
    const port = viewer.lastIndexOf(":");
    const address = port > 0 ? viewer.slice(0, port) : "";
    if (isAddress(address)) return address;
  }
  return request.headers.get("CF-Connecting-IP");
}

/// An IPv4 address in dotted quads, or an IPv6 address in hex groups (CloudFront writes IPv6 unbracketed).
function isAddress(text) {
  if (/^(25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)(\.(25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)){3}$/.test(text)) return true;
  return text.includes(":") && text.length <= 45 && /^[0-9a-fA-F:.]+$/.test(text) && text.split("::").length <= 2;
}

/// The counter a visitor's requests share: an IPv4 address whole, an IPv6 address by its subscriber prefix.
export function visitorKey(address, policy) {
  if (!address.includes(":")) return address;
  const [head = "", tail = ""] = address.toLowerCase().replace(/^\[|\]$/g, "").split("::");
  const left = head === "" ? [] : head.split(":");
  const right = tail === "" ? [] : tail.split(":");
  const groups = address.includes("::") ? [...left, ...new Array(Math.max(0, 8 - left.length - right.length)).fill("0"), ...right] : left;
  const kept = groups.slice(0, policy.ipv6_prefix_bits / 16).map((group) => group.replace(/^0+(?=.)/, ""));
  return `${kept.join(":")}::/${policy.ipv6_prefix_bits}`;
}
