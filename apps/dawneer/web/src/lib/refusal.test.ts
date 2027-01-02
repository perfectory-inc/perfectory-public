import { expect, it } from "vitest";
import { ApiError, NotSignedIn } from "../api/client";
import { refusal } from "./refusal";

it("says the screen's own words by code, then by status", () => {
  const words = { changed: "그 사이에 바뀌었습니다.", 409: "겹칩니다.", "5xx": "적지 못했습니다." };
  expect(refusal(new ApiError(409, "x", "changed"), words)).toBe("그 사이에 바뀌었습니다.");
  expect(refusal(new ApiError(409, "x", "else"), words)).toBe("겹칩니다.");
  expect(refusal(new ApiError(502, "x"), words)).toBe("적지 못했습니다.");
});

it("shows a service's sentence only when it is one for staff", () => {
  expect(refusal(new ApiError(413, "보낸 내용이 너무 큽니다."))).toBe("보낸 내용이 너무 큽니다.");
  expect(refusal(new ApiError(400, "invalid cursor"))).toContain("받아들이지 않았습니다");
  expect(refusal(new ApiError(413, "<html>너무 큼</html>"))).toContain("받아들이지 않았습니다");
});

it("never shows what a browser or a gateway wrote", () => {
  expect(refusal(new TypeError("Failed to fetch"))).toContain("닿지 못했습니다");
  expect(refusal(new NotSignedIn())).toContain("다시 로그인");
  expect(refusal(new ApiError(502, "<html>502 Bad Gateway</html>"))).toContain("답하지 않았습니다");
});
