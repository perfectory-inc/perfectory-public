import { dehydrate, QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { hydrateRoot } from "react-dom/client";
import { renderToString } from "react-dom/server";
import { afterEach, expect, test, vi } from "vitest";
import { Panel } from "./parts/Panel";
import {
  GivenReads,
  LostReads,
  Read,
  useExtra,
  usePages,
  useRead,
  useReads,
  useWhole,
} from "./read";

afterEach(cleanup);

const newClient = () => new QueryClient({ defaultOptions: { queries: { retry: false } } });
const show = (what: ReactNode, client = newClient()) =>
  render(<QueryClientProvider client={client}>{what}</QueryClientProvider>);
const asked = (name: string, queryFn: () => Promise<string>) => ({ queryKey: [name], queryFn });
const said = (read: Read<unknown>) =>
  read.match({ waiting: () => "기다림", lost: () => "못 읽음", read: (value) => `읽음: ${value}` });
const again = (read: Read<unknown>) =>
  read.match({ waiting: () => {}, lost: (lost) => lost.again(), read: () => {} });
const failsOnce = (then: string) =>
  vi.fn(async () => then).mockRejectedValueOnce(new Error("끊김"));

test("못 읽었다가 다시 읽는 동안은 기다리는 것이고, 한 번 읽은 것은 다시 읽지 못해도 읽은 것이다", async () => {
  const client = newClient();
  const { promise, resolve } = Promise.withResolvers<string>();
  const queryFn = vi.fn(() => promise).mockRejectedValueOnce(new Error("끊김"));
  let read = Read.of("");
  const One = () => {
    read = useRead(asked("하나", queryFn));
    return said(read);
  };
  show(<One />, client);
  expect(await screen.findByText("못 읽음")).toBeDefined();
  act(() => again(read));
  expect(await screen.findByText("기다림")).toBeDefined();
  resolve("가");
  expect(await screen.findByText("읽음: 가")).toBeDefined();
  queryFn.mockRejectedValueOnce(new Error("끊김"));
  await act(() => client.refetchQueries());
  expect(client.getQueryState(["하나"])?.status).toBe("error");
  expect(screen.getByText("읽음: 가")).toBeDefined();
});

test("함께 읽은 것은 하나만 못 읽어도 못 읽은 것이고, 다시 읽기는 못 읽은 것만 다시 읽는다", async () => {
  const good = vi.fn(async () => "가");
  const bad = failsOnce("나");
  let both = Read.of<unknown>("");
  const Both = () => {
    both = Read.all(useReads([asked("하나", good), asked("둘", bad)])).map((all) => all.join());
    return said(both);
  };
  show(<Both />);
  expect(await screen.findByText("못 읽음")).toBeDefined();
  act(() => again(both));
  expect(await screen.findByText("읽음: 가,나")).toBeDefined();
  expect([good, bad].map(({ mock }) => mock.calls.length)).toEqual([1, 2]);
});

test("판의 곁에서 못 읽은 것은 판이 그 이름으로 말하고, 다시 읽으면 지운다", async () => {
  const price = failsOnce("값");
  const Beside = ({ name }: { name: string }) =>
    useExtra(useRead(asked("값", price)), name) ?? "없음";
  show(
    <LostReads>
      <Panel title="땅">
        <Beside name="실거래" />
        <Beside name="실거래" />
      </Panel>
    </LostReads>,
  );
  expect(await screen.findByText("불러오지 못한 것: 실거래")).toBeDefined();
  fireEvent.click(screen.getByText("다시 불러오기"));
  expect(await screen.findAllByText(/값/)).toHaveLength(1);
  expect(screen.queryByText(/불러오지 못한 것/)).toBeNull();
  expect(() => show(<Beside name="실거래" />)).toThrow("실거래");
});

test("안에 또 있는 자리는 바깥의 판이 함께 말하고, 따로 모으는 자리는 제 판이 말한다", async () => {
  const Beside = ({ name }: { name: string }) => {
    useExtra(useRead(asked(name, () => Promise.reject(new Error("끊김")))), name);
    return null;
  };
  show(
    <LostReads>
      <Panel title="바깥">
        <Beside name="땅" />
        <LostReads>
          <Beside name="실거래" />
        </LostReads>
      </Panel>
      <LostReads apart>
        <Panel title="따로">
          <Beside name="사진" />
        </Panel>
      </LostReads>
    </LostReads>,
  );
  expect(await screen.findByText("불러오지 못한 것: 땅 · 실거래")).toBeDefined();
  expect(await screen.findByText("불러오지 못한 것: 사진")).toBeDefined();
});

const pagesOf = (last: number, fails: number[] = []) => ({
  queryKey: ["쪽"],
  queryFn: vi.fn(async ({ pageParam }: { pageParam: number }) => {
    if (fails.includes(pageParam)) {
      fails.splice(fails.indexOf(pageParam), 1);
      throw new Error("끊김");
    }
    return { at: pageParam };
  }),
  initialPageParam: 1,
  getNextPageParam: ({ at }: { at: number }) => (at < last ? at + 1 : undefined),
});
const numbers = (pages: readonly { at: number }[]) => pages.map(({ at }) => at).join();

test("이어 읽다 못 읽은 쪽은 앞의 쪽을 남긴 채 그렇다고 말한다", async () => {
  let more: (() => void) | undefined;
  const query = pagesOf(2, [2]);
  const List = () =>
    said(
      usePages(query).map((listed) =>
        listed.match({
          whole: (pages) => `${numbers(pages)} 끝`,
          more: (pages, next, busy) => {
            more = next;
            return `${numbers(pages)} ${busy ? "잇는 중" : "더 있음"}`;
          },
          lost: (pages, again) => {
            more = again;
            return `${numbers(pages)} 못 이음`;
          },
        }),
      ),
    );
  show(<List />);
  expect(await screen.findByText("읽음: 1 더 있음")).toBeDefined();
  act(() => more?.());
  expect(await screen.findByText("읽음: 1 못 이음")).toBeDefined();
  const { promise, resolve } = Promise.withResolvers<{ at: number }>();
  query.queryFn.mockReturnValueOnce(promise);
  act(() => more?.());
  expect(await screen.findByText("읽음: 1 잇는 중")).toBeDefined();
  act(() => more?.());
  resolve({ at: 2 });
  expect(await screen.findByText("읽음: 1,2 끝")).toBeDefined();
  expect(query.queryFn).toHaveBeenCalledTimes(3);
});

test("끝까지 읽는 것은 다 읽어야 읽은 것이고, 못 읽은 쪽부터 다시 읽는다", async () => {
  let read = Read.of<unknown>("");
  const query = pagesOf(3, [3]);
  const Whole = ({ enough }: { enough?: number }) => {
    read = useWhole(query, (pages) => pages.length === enough).map(numbers);
    return said(read);
  };
  const { unmount } = show(<Whole />);
  expect(await screen.findByText("못 읽음")).toBeDefined();
  act(() => again(read));
  expect(await screen.findByText("읽음: 1,2,3")).toBeDefined();
  unmount();
  show(<Whole enough={2} />);
  expect(await screen.findByText("읽음: 1,2")).toBeDefined();
});

test("묻지 않은 것은 읽을 것이 없는 것이다", () => {
  const None = () => [useRead(null), usePages(null), useWhole(null)].map(said).join();
  show(<None />);
  expect(screen.getByText(Array(3).fill("읽음: undefined").join())).toBeDefined();
});

test("서버가 그린 것을 이어받는 동안에는 서버가 준 것만 읽은 것이다", async () => {
  const server = newClient();
  server.setQueryData(["준 것"], "가");
  const state = dehydrate(server);
  const One = ({ name }: { name: string }) => (
    <p>{said(useRead({ ...asked(name, async () => "나"), staleTime: Infinity }))}</p>
  );
  const page = (client: QueryClient) => (
    <QueryClientProvider client={client}>
      <GivenReads state={state}>
        <One name="준 것" />
        <One name="먼저 읽은 것" />
      </GivenReads>
    </QueryClientProvider>
  );
  const box = document.body.appendChild(document.createElement("div"));
  box.innerHTML = renderToString(page(newClient()));
  expect(box.textContent).toBe("읽음: 가기다림");

  const mine = newClient();
  mine.setQueryData(["먼저 읽은 것"], "나");
  const wrong = vi.fn();
  const root = hydrateRoot(box, page(mine), { onRecoverableError: wrong });
  await waitFor(() => expect(box.textContent).toBe("읽음: 가읽음: 나"));
  expect(wrong).not.toHaveBeenCalled();
  act(() => root.unmount());
});
