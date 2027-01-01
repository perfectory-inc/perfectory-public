import { QueryClient, QueryClientProvider, queryOptions } from "@tanstack/react-query";
import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { type How, type Once, shownIn, useSend } from "./send";

/** 답할 때까지 가고 있는 청들. */
let asked: { value: unknown; key: string; ok: (answer?: unknown) => void; no: () => void }[];
let client: QueryClient;
const has = queryOptions({ queryKey: ["has"], queryFn: async (): Promise<string[]> => [] });
const kept = () => client.getQueryData(has.queryKey);

beforeEach(() => {
  asked = [];
  client = new QueryClient();
  client.setQueryData(has.queryKey, ["가"]);
});
afterEach(cleanup);

const send = (value: unknown, { "Idempotency-Key": key }: Once) =>
  new Promise<unknown>((ok, no) => asked.push({ value, key, ok, no: () => no(new Error("끊김")) }));
const use = (how: Omit<How<string, unknown>, "send">) =>
  renderHook(() => useSend<string>({ send, ...how }), {
    wrapper: ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={client}>{children}</QueryClientProvider>
    ),
  }).result;
const settle = (what: () => void) =>
  act(async () => {
    what();
    // 그려 달라는 말은 다음 차례에야 예약된다.
    for (const _ of [1, 2]) await new Promise((next) => setTimeout(next));
  });
/** 누른 글자를 목록에 더한 모습. */
const added = (value: string) => [shownIn(has.queryKey, (now) => [...now, value])];

test("그려지기 전에 두 번 누른 것은 한 번 간다", async () => {
  const sending = use({ shows: "after" });
  await settle(() => {
    sending.current.send("나");
    sending.current.send("나");
  });
  expect(asked).toHaveLength(1);
  expect(sending.current).toMatchObject({ busy: true, sent: "나" });
  await settle(() => asked[0]?.ok("답"));
  expect(sending.current).toMatchObject({ busy: false, answer: "답", error: null });
  await settle(() => sending.current.send("나"));
  expect(asked).toHaveLength(2);
});

test("하고 나서 떠나는 화면은 떠날 때까지 돌고 더 보내지 않는다", async () => {
  const sending = use({ shows: "after", leaves: true });
  await settle(() => sending.current.send("나"));
  await settle(() => asked[0]?.ok());
  await settle(() => sending.current.send("나"));
  expect(sending.current.busy).toBe(true);
  expect(asked).toHaveLength(1);
});

test("안 된 것을 다시 보내면 같은 열쇠로 가고, 다른 것과 된 뒤의 것은 새 열쇠로 간다", async () => {
  const sending = use({ shows: "after" });
  for (const [value, well] of [
    ["나", false],
    ["나", true],
    ["나", false],
    ["다", true],
  ] as const) {
    await settle(() => sending.current.send(value));
    await settle(() => (well ? asked.at(-1)?.ok() : asked.at(-1)?.no()));
  }
  const [first, again, after, other] = asked.map(({ key }) => key);
  expect(again).toBe(first);
  expect(new Set([first, after, other]).size).toBe(3);
});

test("누른 값은 답보다 먼저 보이고, 거절되면 전의 것으로 돌아가고 까닭이 남는다", async () => {
  const refused = vi.fn();
  const sending = use({ shows: added, refused });
  await settle(() => sending.current.send("나"));
  expect(kept()).toEqual(["가", "나"]);
  await settle(() => asked[0]?.no());
  expect(kept()).toEqual(["가"]);
  expect(refused).toHaveBeenCalledOnce();
  expect(sending.current.error).toEqual(new Error("끊김"));
});

test("바로 보이는 것은 빨리 이어 눌러도 다 보이고, 누른 차례대로 하나씩 가고, 마지막 뒤에 한 번 다시 읽는다", async () => {
  const reread = vi.spyOn(client, "invalidateQueries");
  const sending = use({ shows: added });
  await settle(() => {
    sending.current.send("나");
    sending.current.send("나");
    sending.current.send("다");
  });
  expect(kept()).toEqual(["가", "나", "다"]);
  expect(asked.map(({ value }) => value)).toEqual(["나"]);
  await settle(() => asked[0]?.ok());
  await waitFor(() => expect(asked.map(({ value }) => value)).toEqual(["나", "다"]));
  expect(reread).not.toHaveBeenCalled();
  await settle(() => asked[1]?.ok());
  expect(reread).toHaveBeenCalledExactlyOnceWith({ queryKey: has.queryKey });
});

test("앞의 것의 답을 적거나 앞의 것을 되돌려도, 이어 누른 것은 그대로 보인다", async () => {
  const done = (answer: unknown) => client.setQueryData(has.queryKey, answer as string[]);
  const sending = use({ shows: added, done });
  await settle(() => {
    for (const value of ["나", "다", "라"]) sending.current.send(value);
  });
  await settle(() => asked[0]?.ok(["가", "나!"]));
  expect(kept()).toEqual(["가", "나!", "다", "라"]);
  await settle(() => asked[1]?.no());
  expect(kept()).toEqual(["가", "나", "라"]);
});

test("잊으면 가던 것의 답이 와도 이번만의 일은 하지 않고, 새것을 보낼 수 있다", async () => {
  const done = vi.fn();
  const sending = use({ shows: "after" });
  await settle(() => sending.current.send("나", { done }));
  await settle(() => sending.current.forget());
  expect(sending.current.busy).toBe(false);
  await settle(() => sending.current.send("다"));
  await settle(() => asked[0]?.ok());
  expect(done).not.toHaveBeenCalled();
  expect(asked).toHaveLength(2);
});

test("다른 단추가 같은 자리에 보인 것이 아직 가고 있으면, 그것이 끝난 뒤에 다시 읽는다", async () => {
  const reread = vi.spyOn(client, "invalidateQueries");
  const [one, other] = [use({ shows: added }), use({ shows: added })];
  await settle(() => one.current.send("나"));
  await settle(() => other.current.send("다"));
  await settle(() => asked[0]?.ok());
  expect(reread).not.toHaveBeenCalled();
  expect(kept()).toEqual(["가", "나", "다"]);
  await settle(() => asked[1]?.ok());
  expect(reread).toHaveBeenCalledOnce();
});
