// @vitest-environment node
import { beforeEach, describe, expect, it, vi } from "vitest";

describe("env schema (SP6-i extension)", () => {
  const originalNodeEnv = process.env.NODE_ENV;

  const setValidProductionEnv = () => {
    vi.stubEnv("NODE_ENV", "production");
    process.env.ZITADEL_ISSUER = "https://auth.gongzzang.test";
    process.env.ZITADEL_CLIENT_ID = "production-client";
    process.env.ZITADEL_AUDIENCE = "production-audience";
    process.env.ZITADEL_ORGANIZATION_ID = "999999999999999901";
    process.env.ZITADEL_REDIRECT_URI = "https://gongzzang.test/api/auth/callback";
    process.env.DATABASE_URL =
      "postgres://gongzzang@db.gongzzang.test:5432/gongzzang?sslmode=require";
    process.env.SESSION_SECRET = "production-session-secret-32-bytes-valid";
    process.env.GONGZZANG_API_URL = "https://api.gongzzang.test";
    process.env.NAVER_MAPS_CLIENT_ID = "naver-client";
    process.env.NEXT_PUBLIC_FOUNDATION_PLATFORM_BASE_URL =
      "https://foundation-platform.gongzzang.test";
    process.env.INTERNAL_AUTH_SECRET = "production-internal-auth-secret-32-valid";
    process.env.DB_POOL_MAX = "2";
  };

  beforeEach(() => {
    vi.resetModules();
    vi.unstubAllEnvs();
    if (originalNodeEnv !== undefined) {
      vi.stubEnv("NODE_ENV", originalNodeEnv);
    }
    delete process.env.INTERNAL_AUTH_SECRET;
    delete process.env.DB_POOL_MAX;
    delete process.env.ZITADEL_ORGANIZATION_ID;
    delete process.env.NEXT_PUBLIC_TILES_MANIFEST_URL;
    delete process.env.NEXT_PUBLIC_FOUNDATION_PLATFORM_BASE_URL;
  });

  it("takes the web's pool size from its task, required in production", async () => {
    setValidProductionEnv();
    process.env.DB_POOL_MAX = "3";
    expect((await import("@/lib/env")).env.DB_POOL_MAX).toBe(3);
    vi.resetModules();
    delete process.env.DB_POOL_MAX;
    await expect(import("@/lib/env")).rejects.toThrow(/Invalid environment/);
    vi.resetModules();
    process.env.DB_POOL_MAX = "0";
    await expect(import("@/lib/env")).rejects.toThrow(/Invalid environment/);
  });

  it("holds a base address without its closing slash", async () => {
    setValidProductionEnv();
    process.env.NEXT_PUBLIC_FOUNDATION_PLATFORM_BASE_URL = "https://foundation.example.com/";
    vi.stubEnv("NEXT_PUBLIC_PARCEL_EDGE_BASE_URL", "https://parcels.example.com/");
    const { env } = await import("@/lib/env");
    vi.unstubAllEnvs();
    expect(env.NEXT_PUBLIC_FOUNDATION_PLATFORM_BASE_URL).toBe("https://foundation.example.com");
    expect(env.NEXT_PUBLIC_PARCEL_EDGE_BASE_URL).toBe("https://parcels.example.com");
  });

  it("refuses production without the members' organization", async () => {
    setValidProductionEnv();
    delete process.env.ZITADEL_ORGANIZATION_ID;
    await expect(import("@/lib/env")).rejects.toThrow(/Invalid environment/);
  });

  it("parses ZITADEL_* and DATABASE_URL when set", async () => {
    process.env.ZITADEL_ISSUER = "http://localhost:8443";
    process.env.ZITADEL_CLIENT_ID = "demo-client";
    process.env.ZITADEL_AUDIENCE = "demo-client";
    process.env.ZITADEL_REDIRECT_URI = "http://localhost:3000/api/auth/callback";
    process.env.DATABASE_URL = "postgres://gongzzang:local@localhost:15432/gongzzang";
    process.env.SESSION_SECRET = "x".repeat(32);
    process.env.GONGZZANG_API_URL = "http://localhost:8080";
    process.env.NAVER_MAPS_CLIENT_ID = "naver-client";

    const { env } = await import("@/lib/env");
    expect(env.ZITADEL_ISSUER).toBe("http://localhost:8443");
    expect(env.SESSION_SECRET.length).toBeGreaterThanOrEqual(32);
  });

  it("parses valid production environment", async () => {
    setValidProductionEnv();

    const { env } = await import("@/lib/env");
    expect(env.DATABASE_URL).toBe(
      "postgres://gongzzang@db.gongzzang.test:5432/gongzzang?sslmode=require",
    );
  });

  it("throws on missing NAVER_MAPS_CLIENT_ID", async () => {
    process.env.ZITADEL_ISSUER = "http://localhost:8443";
    process.env.ZITADEL_CLIENT_ID = "x";
    process.env.ZITADEL_AUDIENCE = "x";
    process.env.ZITADEL_REDIRECT_URI = "http://localhost:3000/api/auth/callback";
    process.env.DATABASE_URL = "postgres://gongzzang:local@localhost:15432/gongzzang";
    process.env.SESSION_SECRET = "x".repeat(32);
    process.env.GONGZZANG_API_URL = "http://localhost:8080";
    delete process.env.NAVER_MAPS_CLIENT_ID;

    await expect(import("@/lib/env")).rejects.toThrow(/Invalid environment/);
  });

  it("throws on placeholder NAVER_MAPS_CLIENT_ID", async () => {
    process.env.ZITADEL_ISSUER = "http://localhost:8443";
    process.env.ZITADEL_CLIENT_ID = "x";
    process.env.ZITADEL_AUDIENCE = "x";
    process.env.ZITADEL_REDIRECT_URI = "http://localhost:3000/api/auth/callback";
    process.env.DATABASE_URL = "postgres://gongzzang:local@localhost:15432/gongzzang";
    process.env.SESSION_SECRET = "x".repeat(32);
    process.env.GONGZZANG_API_URL = "http://localhost:8080";
    process.env.NAVER_MAPS_CLIENT_ID = "naver-maps-placeholder";

    await expect(import("@/lib/env")).rejects.toThrow(/Invalid environment/);
  });

  it("throws on missing GONGZZANG_API_URL in production", async () => {
    vi.stubEnv("NODE_ENV", "production");
    process.env.ZITADEL_ISSUER = "https://auth.gongzzang.test";
    process.env.ZITADEL_CLIENT_ID = "production-client";
    process.env.ZITADEL_AUDIENCE = "production-audience";
    process.env.ZITADEL_REDIRECT_URI = "https://gongzzang.test/api/auth/callback";
    process.env.DATABASE_URL =
      "postgres://gongzzang@db.gongzzang.test:5432/gongzzang?sslmode=require";
    process.env.SESSION_SECRET = "x".repeat(32);
    process.env.NAVER_MAPS_CLIENT_ID = "naver-client";
    process.env.INTERNAL_AUTH_SECRET = "production-internal-auth-secret-32-valid";
    delete process.env.GONGZZANG_API_URL;

    await expect(import("@/lib/env")).rejects.toThrow(/Invalid environment/);
  });

  it("leaves NEXT_PUBLIC_FOUNDATION_PLATFORM_BASE_URL unset in production", async () => {
    setValidProductionEnv();
    delete process.env.NEXT_PUBLIC_FOUNDATION_PLATFORM_BASE_URL;

    const { env } = await import("@/lib/env");
    expect(env.NEXT_PUBLIC_FOUNDATION_PLATFORM_BASE_URL).toBeUndefined();
  });

  it("throws on missing SESSION_SECRET", async () => {
    delete process.env.SESSION_SECRET;
    process.env.ZITADEL_ISSUER = "http://localhost:8443";
    process.env.ZITADEL_CLIENT_ID = "x";
    process.env.ZITADEL_AUDIENCE = "x";
    process.env.ZITADEL_REDIRECT_URI = "http://localhost:3000/api/auth/callback";
    process.env.DATABASE_URL =
      "postgres://gongzzang@db.gongzzang.test:5432/gongzzang?sslmode=require";
    process.env.NAVER_MAPS_CLIENT_ID = "naver-client";

    await expect(import("@/lib/env")).rejects.toThrow(/Invalid environment/);
  });

  it("throws on too-short SESSION_SECRET (< 32 chars)", async () => {
    process.env.SESSION_SECRET = "short";
    process.env.ZITADEL_ISSUER = "http://localhost:8443";
    process.env.ZITADEL_CLIENT_ID = "x";
    process.env.ZITADEL_AUDIENCE = "x";
    process.env.ZITADEL_REDIRECT_URI = "http://localhost:3000/api/auth/callback";
    process.env.DATABASE_URL =
      "postgres://gongzzang@db.gongzzang.test:5432/gongzzang?sslmode=require";
    process.env.NAVER_MAPS_CLIENT_ID = "naver-client";

    await expect(import("@/lib/env")).rejects.toThrow();
  });

  it("throws on example SESSION_SECRET in production", async () => {
    vi.stubEnv("NODE_ENV", "production");
    process.env.ZITADEL_ISSUER = "https://auth.gongzzang.test";
    process.env.ZITADEL_CLIENT_ID = "production-client";
    process.env.ZITADEL_AUDIENCE = "production-audience";
    process.env.ZITADEL_REDIRECT_URI = "https://gongzzang.test/api/auth/callback";
    process.env.DATABASE_URL =
      "postgres://gongzzang@db.gongzzang.test:5432/gongzzang?sslmode=require";
    process.env.SESSION_SECRET = "change-me-to-random-32-byte-base64-string-aaaaaaaaaa";
    process.env.GONGZZANG_API_URL = "https://api.gongzzang.test";
    process.env.NAVER_MAPS_CLIENT_ID = "naver-client";
    process.env.NEXT_PUBLIC_FOUNDATION_PLATFORM_BASE_URL =
      "https://foundation-platform.gongzzang.test";
    process.env.INTERNAL_AUTH_SECRET = "production-internal-auth-secret-32-valid";

    await expect(import("@/lib/env")).rejects.toThrow(/Invalid environment/);
  });

  it("throws on repeated-character SESSION_SECRET in production", async () => {
    setValidProductionEnv();
    process.env.SESSION_SECRET = "x".repeat(32);

    await expect(import("@/lib/env")).rejects.toThrow(/SESSION_SECRET/);
  });

  it("throws on missing INTERNAL_AUTH_SECRET in production", async () => {
    vi.stubEnv("NODE_ENV", "production");
    process.env.ZITADEL_ISSUER = "https://auth.gongzzang.test";
    process.env.ZITADEL_CLIENT_ID = "production-client";
    process.env.ZITADEL_AUDIENCE = "production-audience";
    process.env.ZITADEL_REDIRECT_URI = "https://gongzzang.test/api/auth/callback";
    process.env.DATABASE_URL =
      "postgres://gongzzang@db.gongzzang.test:5432/gongzzang?sslmode=require";
    process.env.SESSION_SECRET = "x".repeat(32);
    process.env.GONGZZANG_API_URL = "https://api.gongzzang.test";
    process.env.NAVER_MAPS_CLIENT_ID = "naver-client";
    process.env.NEXT_PUBLIC_FOUNDATION_PLATFORM_BASE_URL =
      "https://foundation-platform.gongzzang.test";
    delete process.env.INTERNAL_AUTH_SECRET;

    await expect(import("@/lib/env")).rejects.toThrow(/Invalid environment/);
  });

  it("throws on development INTERNAL_AUTH_SECRET in production", async () => {
    vi.stubEnv("NODE_ENV", "production");
    process.env.ZITADEL_ISSUER = "https://auth.gongzzang.test";
    process.env.ZITADEL_CLIENT_ID = "production-client";
    process.env.ZITADEL_AUDIENCE = "production-audience";
    process.env.ZITADEL_REDIRECT_URI = "https://gongzzang.test/api/auth/callback";
    process.env.DATABASE_URL =
      "postgres://gongzzang@db.gongzzang.test:5432/gongzzang?sslmode=require";
    process.env.SESSION_SECRET = "x".repeat(32);
    process.env.GONGZZANG_API_URL = "https://api.gongzzang.test";
    process.env.NAVER_MAPS_CLIENT_ID = "naver-client";
    process.env.NEXT_PUBLIC_FOUNDATION_PLATFORM_BASE_URL =
      "https://foundation-platform.gongzzang.test";
    process.env.INTERNAL_AUTH_SECRET = "dev-internal-auth-must-be-shared";

    await expect(import("@/lib/env")).rejects.toThrow(/Invalid environment/);
  });

  it("throws on too-short INTERNAL_AUTH_SECRET in production", async () => {
    setValidProductionEnv();
    process.env.INTERNAL_AUTH_SECRET = "production-short-secret";

    await expect(import("@/lib/env")).rejects.toThrow(/INTERNAL_AUTH_SECRET/);
  });

  it("throws on repeated-character INTERNAL_AUTH_SECRET in production", async () => {
    setValidProductionEnv();
    process.env.INTERNAL_AUTH_SECRET = "x".repeat(32);

    await expect(import("@/lib/env")).rejects.toThrow(/INTERNAL_AUTH_SECRET/);
  });

  it("throws on placeholder ZITADEL_CLIENT_ID in production", async () => {
    vi.stubEnv("NODE_ENV", "production");
    process.env.ZITADEL_ISSUER = "https://auth.gongzzang.test";
    process.env.ZITADEL_CLIENT_ID = "ci-placeholder";
    process.env.ZITADEL_AUDIENCE = "production-audience";
    process.env.ZITADEL_REDIRECT_URI = "https://gongzzang.test/api/auth/callback";
    process.env.DATABASE_URL =
      "postgres://gongzzang@db.gongzzang.test:5432/gongzzang?sslmode=require";
    process.env.SESSION_SECRET = "production-session-secret-32-bytes-valid";
    process.env.GONGZZANG_API_URL = "https://api.gongzzang.test";
    process.env.NAVER_MAPS_CLIENT_ID = "naver-client";
    process.env.NEXT_PUBLIC_FOUNDATION_PLATFORM_BASE_URL =
      "https://foundation-platform.gongzzang.test";
    process.env.INTERNAL_AUTH_SECRET = "production-internal-auth-secret-32-valid";

    await expect(import("@/lib/env")).rejects.toThrow(/Invalid environment/);
  });

  it("throws on placeholder ZITADEL_AUDIENCE in production", async () => {
    vi.stubEnv("NODE_ENV", "production");
    process.env.ZITADEL_ISSUER = "https://auth.gongzzang.test";
    process.env.ZITADEL_CLIENT_ID = "production-client";
    process.env.ZITADEL_AUDIENCE = "ci-placeholder";
    process.env.ZITADEL_REDIRECT_URI = "https://gongzzang.test/api/auth/callback";
    process.env.DATABASE_URL =
      "postgres://gongzzang@db.gongzzang.test:5432/gongzzang?sslmode=require";
    process.env.SESSION_SECRET = "production-session-secret-32-bytes-valid";
    process.env.GONGZZANG_API_URL = "https://api.gongzzang.test";
    process.env.NAVER_MAPS_CLIENT_ID = "naver-client";
    process.env.NEXT_PUBLIC_FOUNDATION_PLATFORM_BASE_URL =
      "https://foundation-platform.gongzzang.test";
    process.env.INTERNAL_AUTH_SECRET = "production-internal-auth-secret-32-valid";

    await expect(import("@/lib/env")).rejects.toThrow(/Invalid environment/);
  });

  it("accepts a loopback GONGZZANG_API_URL in production (the API shares the task)", async () => {
    setValidProductionEnv();
    process.env.GONGZZANG_API_URL = "http://127.0.0.1:8080";

    const { env } = await import("@/lib/env");
    expect(env.GONGZZANG_API_URL).toBe("http://127.0.0.1:8080");
  });

  it("throws on localhost NEXT_PUBLIC_FOUNDATION_PLATFORM_BASE_URL in production", async () => {
    setValidProductionEnv();
    process.env.NEXT_PUBLIC_FOUNDATION_PLATFORM_BASE_URL = "http://127.0.0.1:18082";

    await expect(import("@/lib/env")).rejects.toThrow(/Invalid environment/);
  });

  it("throws on http ZITADEL_ISSUER in production", async () => {
    setValidProductionEnv();
    process.env.ZITADEL_ISSUER = "http://auth.gongzzang.test";

    await expect(import("@/lib/env")).rejects.toThrow(/Invalid environment/);
  });

  it("throws on http ZITADEL_REDIRECT_URI in production", async () => {
    setValidProductionEnv();
    process.env.ZITADEL_REDIRECT_URI = "http://gongzzang.test/api/auth/callback";

    await expect(import("@/lib/env")).rejects.toThrow(/Invalid environment/);
  });

  it("throws on localhost NEXT_PUBLIC_TILES_MANIFEST_URL in production", async () => {
    setValidProductionEnv();
    process.env.NEXT_PUBLIC_TILES_MANIFEST_URL = "http://localhost:18082/v1/map/tiles/manifest";

    await expect(import("@/lib/env")).rejects.toThrow(/Invalid environment/);
  });

  it("throws on localhost DATABASE_URL in production", async () => {
    setValidProductionEnv();
    process.env.DATABASE_URL = "postgres://gongzzang@localhost:5432/gongzzang?sslmode=require";

    await expect(import("@/lib/env")).rejects.toThrow(/DATABASE_URL/);
  });

  it("throws on a DATABASE_URL without sslmode in production", async () => {
    setValidProductionEnv();
    process.env.DATABASE_URL = "postgres://gongzzang@db.gongzzang.test:5432/gongzzang";

    await expect(import("@/lib/env")).rejects.toThrow(/DATABASE_URL/);
  });
});
