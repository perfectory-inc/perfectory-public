// @vitest-environment happy-dom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { renderHook, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { expect, it, vi } from "vitest";
import { useNames } from "./names";

it("asks for each number once, however many screens hold it", async () => {
  const queries = new QueryClient();
  const wrapper = ({ children }: { children: ReactNode }) => <QueryClientProvider client={queries}>{children}</QueryClientProvider>;
  const ask = vi.fn(async (numbers: string[]) => numbers.map((one) => [one, one === "4" ? undefined : `이름 ${one}`] as const));
  const { result, rerender } = renderHook(({ numbers }) => useNames("보기", numbers, 2, ask), { wrapper, initialProps: { numbers: ["2", "1", "3", "1"] } });
  await waitFor(() => expect(result.current.names.get("3")).toBe("이름 3"));
  expect(ask.mock.calls.map(([numbers]) => numbers)).toEqual([["1", "2"], ["3"]]);

  rerender({ numbers: ["4", "1"] });
  // What is known already is named at once.
  expect([result.current.names.get("1"), result.current.names.has("4"), result.current.waits]).toEqual(["이름 1", false, true]);
  await waitFor(() => expect(result.current.waits).toBe(false));
  rerender({ numbers: ["4", "3"] });
  await waitFor(() => expect(result.current.waits).toBe(false));
  expect(ask.mock.calls.map(([numbers]) => numbers).slice(2)).toEqual([["4"]]);
});
