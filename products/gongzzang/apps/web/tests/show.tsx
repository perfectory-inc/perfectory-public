/** 새 화면을 세워 보는 시험의 바탕: 말, 질의, 문의 주소, 회원, 그리고 플랫폼을 대신 답하는 중계. */

import { LostReads, type Read } from "@perfectory/ui/read";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen } from "@testing-library/react";
import { NextIntlClientProvider } from "next-intl";
import { vi } from "vitest";
import type { Membership } from "@/lib/data/membership";
import { words } from "@/lib/i18n/words";
import { InquiryAddress } from "@/lib/inquiry";
import { MemberProvider } from "@/screens/frame/member";
import { regionsAt } from "./regions";

export { words };

interface Around {
  readonly inquiry?: string;
  readonly member?: Partial<Membership> | null;
}

export const framed = (ui: React.ReactNode, { inquiry, member = null }: Around = {}) => (
  <NextIntlClientProvider
    locale="ko"
    timeZone="Asia/Seoul"
    messages={words}
    onError={(error) => {
      throw error;
    }}
  >
    <QueryClientProvider
      client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
    >
      <InquiryAddress value={inquiry}>
        <MemberProvider membership={member as Membership | null} belongings={null}>
          <LostReads>{ui}</LostReads>
        </MemberProvider>
      </InquiryAddress>
    </QueryClientProvider>
  </NextIntlClientProvider>
);

/** 읽은 값, 또는 아직 읽는 중이거나 못 읽은 것. */
export const said = <T,>(read: Read<T>) =>
  read.match<T | "waiting" | "lost">({
    waiting: () => "waiting",
    lost: () => "lost",
    read: (value) => value,
  });

/** `container` 를 주면 거기 서버가 그려 둔 것을 이어받아요. */
export function show(
  ui: React.ReactNode,
  { container, ...around }: Around & { readonly container?: HTMLElement } = {},
) {
  return render(framed(ui, around), container && { container, hydrate: true });
}

/** 회원 서비스를 대신해 답해요: `"POST /me/claims"` 처럼 부른 것과 보낸 것을 받아요. 답이 없으면 204. */
export function answerPlatform(
  answer: (call: string, body: unknown) => Response | Promise<Response> | undefined,
): (call: string) => unknown[] {
  const sent: [string, unknown][] = [];
  vi.stubGlobal("fetch", async (address: string, { method = "GET", body }: RequestInit = {}) => {
    const call = `${method} ${String(address).replace("/api/platform/v1", "")}`;
    const said = typeof body === "string" ? JSON.parse(body) : body;
    sent.push([call, said]);
    const answered = answer(call, said);
    if (answered) return answered;
    const regions = regionsAt(address);
    return regions ? Response.json(regions) : new Response(null, { status: 204 });
  });
  return (call) => sent.filter(([made]) => made === call).map(([, body]) => body);
}

export const refusal = (status: number, code: string): Response =>
  Response.json({ status, code }, { status });

export const press = (name: string | RegExp): boolean =>
  fireEvent.click(screen.getByRole("button", { name }));

/** 펼치는 칸에서 하나를 골라요. */
export function choose(field: string, option: string): void {
  press(new RegExp(field));
  fireEvent.click(screen.getByRole("option", { name: option }));
}

/** 목록의 끝이 늘 보이는 화면이에요: 다음 쪽이 있으면 끝까지 이어 읽어요. */
export class InView {
  constructor(private readonly seen: IntersectionObserverCallback) {}
  observe() {
    this.seen(
      [{ isIntersecting: true } as IntersectionObserverEntry],
      this as unknown as IntersectionObserver,
    );
  }
  unobserve() {}
  disconnect() {}
}

/** 시험의 브라우저는 그림을 열지 못해요. 「photo」로 시작하는 파일만 사진으로 열어요, 이름과 형식이 무엇이든. */
export function openPhotos(): void {
  vi.stubGlobal("createImageBitmap", async (file: Blob) => {
    if (!(await file.text()).startsWith("photo")) throw new DOMException("", "InvalidStateError");
    return { width: 4, height: 3, close: () => {} };
  });
}

/** 이름만 사진인 파일: 옛 주소가 사진 대신 준 쪽. */
export const notPhoto = (name: string) =>
  new File(["<html>403 Forbidden</html>"], name, { type: "image/jpeg" });
