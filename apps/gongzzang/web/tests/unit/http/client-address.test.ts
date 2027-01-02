import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { env } from "@/lib/env";
import { clientAddress } from "@/lib/http/client-address";

const headers = (init: Record<string, string>) => new Headers(init);

describe("client address", () => {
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

  describe("behind the front", () => {
    const VIEWER = "CloudFront-Viewer-Address";
    beforeEach(() => {
      env.VIEWER_ADDRESS_HEADER = VIEWER;
    });
    afterEach(() => {
      env.VIEWER_ADDRESS_HEADER = undefined;
    });

    it.each([
      ["198.51.100.7:51234", "198.51.100.7"],
      ["2001:db8:1:2::5:443", "2001:db8:1:2::/64"],
    ])("counts the visitor the front names, not the front: %s", (named, as) => {
      expect(
        clientAddress(headers({ [VIEWER]: named, "x-forwarded-for": "6.6.6.6, 203.0.113.10" })),
      ).toBe(as);
    });

    it.each(["", "nobody", "198.51.100.7", "forged:1"])(
      "keeps to the nearest hop when it names no address: %j",
      (named) => {
        expect(clientAddress(headers({ [VIEWER]: named, "x-forwarded-for": "203.0.113.10" }))).toBe(
          "203.0.113.10",
        );
      },
    );
  });

  it("does not read the front's header where no front is named", () => {
    expect(
      clientAddress(
        headers({ "cloudfront-viewer-address": "6.6.6.6:1", "x-forwarded-for": "203.0.113.10" }),
      ),
    ).toBe("203.0.113.10");
  });
});
