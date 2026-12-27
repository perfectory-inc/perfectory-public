import { afterEach, describe, expect, it, vi } from "vitest";
import { clientAddress } from "@/lib/http/client-address";

const headers = (init: Record<string, string>) => new Headers(init);

describe("client address", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("ignores the caller-written first X-Forwarded-For entry and keeps the hop the nearest proxy appended", () => {
    expect(clientAddress(headers({ "x-forwarded-for": "6.6.6.6, 203.0.113.10" }))).toBe(
      "203.0.113.10",
    );
    expect(clientAddress(headers({ "x-forwarded-for": "7.7.7.7, 203.0.113.10" }))).toBe(
      "203.0.113.10",
    );
  });

  it.each([
    ["2001:db8:1:2:aaaa::1", "2001:db8:1:2::/64"],
    ["2001:DB8:1:2:bbbb:0:0:9", "2001:db8:1:2::/64"],
    ["2001:db8:1:3::1", "2001:db8:1:3::/64"],
    ["2001:db8::1", "2001:db8:0:0::/64"],
    ["fe80::1%eth0", "fe80:0:0:0::/64"],
    ["::ffff:192.0.2.7", "192.0.2.7"],
    ["::ffff:203.0.113.200", "203.0.113.200"],
    ["not an address", "not an address"],
  ])("counts a home's IPv6 addresses as one, and an IPv4 address by itself: %s", (sent, as) => {
    expect(clientAddress(headers({ "x-forwarded-for": `6.6.6.6, ${sent}` }))).toBe(as);
  });

  it("falls back to unknown without any forwarding header", () => {
    expect(clientAddress(headers({}))).toBe("unknown");
  });

  it("does not trust CF-Connecting-IP outside the Cloudflare Workers runtime", () => {
    expect(
      clientAddress(headers({ "cf-connecting-ip": "6.6.6.6", "x-forwarded-for": "203.0.113.10" })),
    ).toBe("203.0.113.10");
  });

  it("uses CF-Connecting-IP on Cloudflare Workers, whatever X-Forwarded-For says", () => {
    vi.stubGlobal("navigator", { userAgent: "Cloudflare-Workers" });
    expect(
      clientAddress(
        headers({ "cf-connecting-ip": "198.51.100.7", "x-forwarded-for": "6.6.6.6, 198.51.100.7" }),
      ),
    ).toBe("198.51.100.7");
  });
});
