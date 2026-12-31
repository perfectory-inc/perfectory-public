// @vitest-environment node

import { NextRequest } from "next/server";
import { afterAll, describe, expect, it, vi } from "vitest";

vi.mock("@/lib/ratelimit", () => ({ checkRate: async () => ({ allowed: true }) }));
vi.mock("@perfectory/web-session", async (original) =>
  (await import("../web-session")).mocked(original),
);
// Before the imports: lib/public-env.ts reads the environment once, when it is first imported.
vi.stubEnv("NEXT_PUBLIC_TILES_MANIFEST_URL", "https://tiles.example.test/runtime-manifest");

const { proxy } = await import("@/proxy");
const { preconnectDataOrigins } = await import("@/lib/browser-data-origins");
const { parcelMediaStore } = await import("@/lib/media/parcel-media");
const { photoSrc } = await import("@perfectory/ui/photo-src");

describe("preconnect hints", () => {
  afterAll(() => {
    vi.unstubAllEnvs();
  });

  it("name only origins the CSP lets the page fetch", async () => {
    const res = await proxy(new NextRequest("https://gongzzang.example.test/login"));
    const connectSrc =
      (res.headers.get("content-security-policy") ?? "")
        .split(";")
        .map((part) => part.trim())
        .find((part) => part.startsWith("connect-src"))
        ?.split(" ") ?? [];

    const origins = preconnectDataOrigins();
    expect(origins).toContain("https://tiles.example.test");
    for (const origin of origins) expect(connectSrc).toContain(origin);
  });

  // On a production host, where the policy is the narrow one a visitor gets.
  it("let the page show a photo from where the web reads it", async () => {
    vi.stubEnv("NODE_ENV", "production");
    const res = await proxy(new NextRequest("https://gongzzang.example.test/login"));
    const imgSrc =
      (res.headers.get("content-security-policy") ?? "")
        .split(";")
        .map((part) => part.trim())
        .find((part) => part.startsWith("img-src"))
        ?.split(" ") ?? [];
    const store = parcelMediaStore();
    for (const folder of ["display", "listing-photo"] as const) {
      const photo = { sha256: "a".repeat(64), media_format: "jpg", folder };
      expect(imgSrc).toContain(new URL(photoSrc(store, photo)).origin);
    }
    expect(imgSrc).not.toContain("https:");
  });

  it("stay within web.dev's few critical origins", () => {
    expect(preconnectDataOrigins().length).toBeLessThanOrEqual(4);
  });
});
