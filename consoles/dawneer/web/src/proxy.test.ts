import { NextRequest } from "next/server";
import { expect, it } from "vitest";
import { proxy } from "./proxy";

it("lets a page run its own scripts alone and show members' documents and listings' photos from where they are kept", () => {
  const policies = [1, 2].map(() => proxy(new NextRequest("https://console.example.test/deals")).headers.get("content-security-policy") ?? "");
  const [first = "", second] = policies;
  expect(first).toMatch(/script-src 'self' 'nonce-[A-Za-z0-9+/=]{24}'; /);
  expect(first).not.toContain("unsafe");
  expect(first).toContain("img-src 'self' blob: https://photos.example.test https://api.example.test;");
  expect(first).toContain("frame-ancestors 'none'; base-uri 'none'; form-action 'self'");
  expect(second).not.toBe(first);
});
