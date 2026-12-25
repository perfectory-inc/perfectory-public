import { describe, expect, it } from "vitest";
import { sanitizeReturnTo } from "@/lib/url";

describe("sanitizeReturnTo", () => {
  it("allows relative path", () => {
    expect(sanitizeReturnTo("/profile")).toBe("/profile");
    expect(sanitizeReturnTo("/listings?page=2")).toBe("/listings?page=2");
  });
  it("blocks absolute http(s)", () => {
    expect(sanitizeReturnTo("https://evil.com")).toBe("/profile");
    expect(sanitizeReturnTo("http://evil.com/x")).toBe("/profile");
  });
  it("blocks protocol-relative", () => {
    expect(sanitizeReturnTo("//evil.com")).toBe("/profile");
  });
  it("blocks backslash trick", () => {
    expect(sanitizeReturnTo("/\\evil.com")).toBe("/profile");
  });
  // 보안 감사 run-1 NV-20 (W125): URL 파서는 탭·개행을 지워 "/<TAB>/host" 를 "//host" 로 푼다.
  it("blocks a tab or newline that a URL parser removes into protocol-relative", () => {
    for (const control of ["\t", "\n", "\r", "\r\n", "\t\t"]) {
      expect(sanitizeReturnTo(`/${control}/evil.com`)).toBe("/profile");
      expect(sanitizeReturnTo(`/${control}/evil.com/path?x=1`)).toBe("/profile");
    }
  });
  it("blocks dot segments that resolve into protocol-relative", () => {
    for (const value of [
      "/.//evil.com",
      "/x/..//evil.com",
      "/%2e//evil.com",
      "/%2E%2e//evil.com/path?x=1",
    ])
      expect(sanitizeReturnTo(value)).toBe("/profile");
    expect(sanitizeReturnTo("/listings//1")).toBe("/listings//1");
  });
  it("returns the parsed same-origin path, without the characters a parser drops", () => {
    expect(sanitizeReturnTo("/listings\t/1?page=2#top")).toBe("/listings/1?page=2#top");
    expect(sanitizeReturnTo("/a/../profile")).toBe("/profile");
  });
  it("falls back on null/empty", () => {
    expect(sanitizeReturnTo(null)).toBe("/profile");
    expect(sanitizeReturnTo("")).toBe("/profile");
    expect(sanitizeReturnTo(undefined)).toBe("/profile");
  });
});
