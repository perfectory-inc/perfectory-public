import { PlatformError } from "@perfectory/platform";
import { expect, it } from "vitest";
import { refusal } from "./refusal";

const refused = (status: number, code?: string, body?: unknown) => new PlatformError(status, code, body);

it("says the screen's own words by code, then by status", () => {
  const words = { changed: "그 사이에 바뀌었습니다.", 409: "겹칩니다.", "5xx": "적지 못했습니다." };
  expect(refusal(refused(409, "changed"), words)).toBe("그 사이에 바뀌었습니다.");
  expect(refusal(refused(409, "else"), words)).toBe("겹칩니다.");
  expect(refusal(refused(502), words)).toBe("적지 못했습니다.");
  // One done before is not one that someone else changed.
  expect(refusal(refused(409, "already_done"), words)).toContain("이미 처리한");
});

it("shows a service's sentence only when it is one for staff", () => {
  expect(refusal(refused(413, undefined, { detail: "보낸 내용이 너무 큽니다." }))).toBe("보낸 내용이 너무 큽니다.");
  expect(refusal(refused(400, "invalid", { detail: "틀렸습니다.", violations: [{ detail: "면적을 고치세요." }] }))).toBe("틀렸습니다. 면적을 고치세요.");
  expect(refusal(refused(400, undefined, { detail: "invalid cursor" }))).toContain("받아들이지 않았습니다");
  expect(refusal(refused(413))).toContain("받아들이지 않았습니다");
});

it("never shows what a browser or a gateway wrote", () => {
  expect(refusal(new TypeError("Failed to fetch"))).toContain("닿지 못했습니다");
  expect(refusal(refused(401))).toContain("다시 로그인");
  expect(refusal(refused(502))).toContain("답하지 않았습니다");
});
