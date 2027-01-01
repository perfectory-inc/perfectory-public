import { cleanup, render, renderHook, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { LastResort, useBroken } from "./broken";

const stopped = Object.assign(new Error("멈춤"), { digest: "1234" });
const reload = vi.fn();
beforeEach(() => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  vi.stubGlobal("location", { reload });
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

test("멈춘 까닭을 기록에 남기고, 서버 기록의 번호나 알리고 받은 번호를 준다", () => {
  expect(renderHook(() => useBroken(stopped)).result.current.number).toBe("1234");
  expect(console.error).toHaveBeenCalledWith(stopped);
  const report = () => "9";
  expect(renderHook(() => useBroken(stopped, report)).result.current.number).toBe("9");
});

test("「다시」는 통째로 연다", () => {
  renderHook(() => useBroken(stopped)).result.current.again();
  expect(reload).toHaveBeenCalledOnce();
});

test("겉까지 멈췄을 때도 까닭과 번호와 「다시」를 준다", () => {
  const words = { title: "멈췄어요", what: "왜", number: "오류 번호", again: "다시" };
  render(<LastResort error={stopped} words={words} />, { container: document });
  for (const said of ["왜", "오류 번호 1234"]) expect(screen.getByText(said)).toBeTruthy();
  expect(screen.getByRole("button", { name: "다시" })).toBeTruthy();
});
