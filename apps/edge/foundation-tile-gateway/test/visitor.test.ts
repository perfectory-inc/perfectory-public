import { describe, expect, it } from "vitest";
import connectionContract from "../../../../config/r2-connections.contract.json";
import { visitorLimits } from "@perfectory/edge-worker/limits";
import { tooManyRequests, visitorSpent } from "@perfectory/edge-worker/visitor";
import { visitorAddress, visitorKey } from "@perfectory/edge-worker/visitor-address";

// Each visitor's allowance at the tile and by-PNU Workers (contract visitor_rate_limit, W139b). Addresses are
// documentation ranges (RFC 5737, RFC 3849).
const policy = connectionContract.visitor_rate_limit;
const AMAZON = policy.viewer_address_asn;

function request(headers: Record<string, string>, asn?: number): Request {
  const made = new Request("https://tiles.example.test/a/0/0/0", { headers });
  if (asn !== undefined) Object.defineProperty(made, "cf", { value: { asn } });
  return made;
}

function limiter(success: boolean) {
  const keys: string[] = [];
  return { keys, limit: async ({ key }: { key: string }) => { keys.push(key); return { success }; } };
}

describe("the visitor a request stands for", () => {
  it("is the front door's viewer only when the request came from Amazon's network", () => {
    const viewer = { [policy.viewer_address_header]: "192.0.2.7:51234", "CF-Connecting-IP": "198.51.100.9" };
    expect(visitorAddress(request(viewer, AMAZON), policy)).toBe("192.0.2.7");
    expect(visitorAddress(request(viewer, 64496), policy)).toBe("198.51.100.9");
    expect(visitorAddress(request(viewer), policy)).toBe("198.51.100.9");
    expect(visitorAddress(request({ [policy.viewer_address_header]: "2001:db8:1:2::5:443", "CF-Connecting-IP": "198.51.100.9" }, AMAZON), policy))
      .toBe("2001:db8:1:2::5");
  });

  it("falls back to the connecting address when the viewer header is not an address", () => {
    for (const forged of ["not-an-ip:1", "999.1.1.1:2", ":3", "192.0.2.7"]) {
      expect(visitorAddress(request({ [policy.viewer_address_header]: forged, "CF-Connecting-IP": "198.51.100.9" }, AMAZON), policy))
        .toBe("198.51.100.9");
    }
  });

  it("counts IPv4 by the address and IPv6 by its subscriber prefix", () => {
    expect(visitorKey("192.0.2.7", policy)).toBe("192.0.2.7");
    expect(visitorKey("2001:db8:1:2:aaaa::5", policy)).toBe("2001:db8:1:2::/64");
    expect(visitorKey("2001:0db8:0001:0002:ffff:1:2:3", policy)).toBe("2001:db8:1:2::/64");
    expect(visitorKey("2001:db8::1", policy)).toBe("2001:db8:0:0::/64");
  });
});

describe("a visitor's allowance", () => {
  const viewer = { "CF-Connecting-IP": "198.51.100.9" };

  it("is spent when the binding says so, and keyed by the visitor", async () => {
    const spent = limiter(false);
    expect(await visitorSpent(request(viewer), spent, "token")).toBe(true);
    expect(spent.keys).toEqual(["198.51.100.9"]);
    expect(await visitorSpent(request(viewer), limiter(true), "token")).toBe(false);
  });

  it("is never spent for our load test's token, nor without a binding", async () => {
    const spent = limiter(false);
    expect(await visitorSpent(request({ ...viewer, [policy.load_token_header]: "token" }), spent, "token")).toBe(false);
    expect(spent.keys).toEqual([]);
    expect(await visitorSpent(request({ ...viewer, [policy.load_token_header]: "other" }), spent, "token")).toBe(true);
    expect(await visitorSpent(request({ ...viewer, [policy.load_token_header]: "" }), limiter(false), "")).toBe(true);
    expect(await visitorSpent(request(viewer), undefined, "token")).toBe(false);
  });

  it("is answered with a 429 no one caches", () => {
    const answer = tooManyRequests(new Headers({ Vary: "Origin" }));
    expect(answer.status).toBe(429);
    expect(answer.headers.get("Cache-Control")).toBe("no-store");
    expect(answer.headers.get("Retry-After")).toBe(String(policy.period_seconds));
    expect(answer.headers.get("Vary")).toBe("Origin");
  });
});

describe("the allowance follows the load test's visitor", () => {
  const journey = {
    units: ["a", "b"], viewport_radius: 1, zoom_out_levels: 2, think_seconds: [2, 5],
    explore: { zoom_out: 1, pan: 1, zoom_in: 1 }, parcel_lanes: ["x", "y"], building: true,
  };

  it("allows an address its visitors, each the heaviest look and the clicks a period fits", () => {
    // 9 + 3 + 9 + 2*9 + 9 + 3 + 9 = 60 tiles a unit; (1 + 2 + 1) requests a click, ceil(10 / 2) clicks.
    expect(visitorLimits({ flows: { journey } }, { period_seconds: 10, visitors_per_address: 1 })).toEqual({ tiles: 120, by_pnu: 20 });
    expect(visitorLimits({ flows: { journey: { ...journey, building: false, think_seconds: [3] } } }, { period_seconds: 10, visitors_per_address: 10 }))
      .toEqual({ tiles: 1200, by_pnu: 120 });
  });
});
