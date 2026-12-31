import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, renderHook, waitFor } from "@testing-library/react";
import type { PropsWithChildren } from "react";
import { expect, test, vi } from "vitest";
import { type Said, type SaidPage, type TalkWays, useTakesBack, useTalk } from "./talk";

const said = (number: number, more: Partial<Said> = {}): Said => ({
  number,
  mine: false,
  text: `글 ${number}`,
  photos: [],
  listing: null,
  visit: null,
  reply_to: null,
  unsent: false,
  idempotency_key: null,
  ...more,
});
const page = (messages: Said[], more = false): SaidPage<Said> => ({
  messages,
  more,
  unsent: [],
  state: "open",
  visits: [],
});

function open(ways: Partial<TalkWays<Said, SaidPage<Said>, object>>, heard = true) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const all: TalkWays<Said, SaidPage<Said>, object> = {
    read: async () => page([]),
    send: async () => said(1, { mine: true }),
    upload: async () => "사진",
    lostPhotos: () => false,
    tellRead: vi.fn(async () => {}),
    tellTyping: async () => {},
    takeBack: async () => {},
    shownIn: () => [],
    ...ways,
  };
  const wrapper = ({ children }: PropsWithChildren) => (
    <QueryClientProvider client={client}>{children}</QueryClientProvider>
  );
  const show = () =>
    renderHook(
      () => ({
        ...useTalk(all, "가", { heard, typed: new Map(), gcTime: 0 }),
        takeBack: useTakesBack(all, "가"),
      }),
      { wrapper },
    );
  return { all, show };
}
const textsOf = (lines: readonly { said?: Said | undefined; text?: string | undefined }[]) =>
  lines.map((line) => line.said?.text ?? line.text);

test("못 보낸 글은 화면을 닫았다 열어도 남고, 다시 보내면 같은 열쇠로 한 번만 적힌다", async () => {
  const send = vi
    .fn()
    .mockRejectedValueOnce(new Error("끊김"))
    .mockImplementation(async (_, { key, text }) =>
      said(2, { mine: true, text, idempotency_key: key }),
    );
  const { show } = open({ read: async () => page([said(1)]), send });
  const first = show();
  await waitFor(() => expect(first.result.current.lines).toHaveLength(1));
  act(() => first.result.current.say("안녕"));
  await waitFor(() => expect(first.result.current.lines[1]?.error).toBeTruthy());
  first.unmount();

  const { result } = show();
  await waitFor(() => expect(textsOf(result.current.lines)).toEqual(["글 1", "안녕"]));
  act(() => result.current.again(result.current.lines[1]?.id ?? ""));
  await waitFor(() => expect(result.current.lines[1]?.said?.number).toBe(2));
  expect(result.current.lines).toHaveLength(2);
  expect(send.mock.calls[0]?.[1].key).toBe(send.mock.calls[1]?.[1].key);
});

test("앞에 못 읽은 글이 더 있으면, 그보다 먼저 보낸 내 글을 그 위에 붙이지 않는다", async () => {
  let there = [said(1)];
  const { show } = open({
    // The last two at first, and then what came after.
    read: async (_, { after }) =>
      after
        ? page(there.filter(({ number }) => number > after))
        : page(there.slice(-2), there.length > 2),
    send: async () => said(2, { mine: true, text: "먼저" }),
  });
  const first = show();
  await waitFor(() => expect(first.result.current.lines).toHaveLength(1));
  act(() => first.result.current.say("먼저"));
  await waitFor(() => expect(textsOf(first.result.current.lines)).toEqual(["글 1", "먼저"]));
  first.unmount();
  // What was read is thrown away once nothing shows it.
  await new Promise((done) => setTimeout(done, 5));

  there = [1, 2, 7, 8, 9].map((number) => said(number));
  const { result } = show();
  await waitFor(() => expect(textsOf(result.current.lines)).toEqual(["글 8", "글 9"]));
});

test("지운 글은 하던 말이 답과 약속까지 비고, 읽음은 새 글마다 한 번만 알린다", async () => {
  const answer = { number: 1, text: "글 1", photos: 2, listing: true, unsent: false };
  const { all, show } = open({
    read: async (_, { after }) =>
      page(
        after
          ? []
          : [said(1, { mine: true, visit: { step: "proposed" } }), said(2, { reply_to: answer })],
      ),
  });
  const { result } = show();
  await waitFor(() => expect(result.current.lines).toHaveLength(2));
  await act(() => result.current.takeBack.mutateAsync(1));
  await waitFor(() => expect(result.current.lines[0]?.said?.unsent).toBe(true));
  expect(result.current.lines[0]?.said).toMatchObject({ text: "", visit: null });
  expect(result.current.lines[1]?.said?.reply_to).toMatchObject({
    text: "",
    photos: 0,
    listing: false,
  });
  expect(all.tellRead).toHaveBeenCalledTimes(1);
  expect(all.tellRead).toHaveBeenCalledWith("가", 2);
});
