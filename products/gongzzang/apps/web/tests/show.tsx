/** 새 화면을 세워 보는 시험의 바탕: 말, 질의, 문의 주소, 회원, 그리고 플랫폼을 대신 답하는 중계. */

import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen } from "@testing-library/react";
import { NextIntlClientProvider } from "next-intl";
import { vi } from "vitest";
import common from "@/lib/i18n/ko.json";
import business from "@/lib/i18n/messages/business.ko.json";
import deals from "@/lib/i18n/messages/deals.ko.json";
import find from "@/lib/i18n/messages/find.ko.json";
import frame from "@/lib/i18n/messages/frame.ko.json";
import gate from "@/lib/i18n/messages/gate.ko.json";
import kept from "@/lib/i18n/messages/kept.ko.json";
import leads from "@/lib/i18n/messages/leads.ko.json";
import listings from "@/lib/i18n/messages/listings.ko.json";
import me from "@/lib/i18n/messages/me.ko.json";
import notifications from "@/lib/i18n/messages/notifications.ko.json";
import sell from "@/lib/i18n/messages/sell.ko.json";
import talks from "@/lib/i18n/messages/talks.ko.json";
import { InquiryAddress } from "@/lib/inquiry";

export const words = {
  ...common,
  ...business,
  ...deals,
  ...find,
  ...frame,
  ...gate,
  ...kept,
  ...leads,
  ...listings,
  ...me,
  ...notifications,
  ...sell,
  ...talks,
};

export function show(ui: React.ReactNode, { inquiry }: { inquiry?: string } = {}) {
  return render(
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
        <InquiryAddress value={inquiry}>{ui}</InquiryAddress>
      </QueryClientProvider>
    </NextIntlClientProvider>,
  );
}

/** 회원 서비스를 대신해 답해요: `"POST /me/claims"` 처럼 부른 것과 보낸 것을 받아요. 답이 없으면 204. */
export function answerPlatform(
  answer: (call: string, body: unknown) => Response | undefined,
): (call: string) => unknown[] {
  const sent: [string, unknown][] = [];
  vi.stubGlobal("fetch", async (address: string, { method = "GET", body }: RequestInit = {}) => {
    const call = `${method} ${String(address).replace("/api/platform/v1", "")}`;
    const said = typeof body === "string" ? JSON.parse(body) : body;
    sent.push([call, said]);
    return answer(call, said) ?? new Response(null, { status: 204 });
  });
  return (call) => sent.filter(([made]) => made === call).map(([, body]) => body);
}

export const refusal = (status: number, code: string): Response =>
  Response.json({ status, code }, { status });

export const press = (name: string | RegExp): boolean =>
  fireEvent.click(screen.getByRole("button", { name }));
