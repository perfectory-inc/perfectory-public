import { render, screen } from "@testing-library/react";
import { NextIntlClientProvider } from "next-intl";
import { expect, it } from "vitest";

import { SuspendedNotice } from "@/components/members/suspended-notice";
import koMessages from "@/lib/i18n/ko.json";
import type { Suspension } from "@/lib/members/membership";

const { rule, noEnd } = koMessages.membership.suspended;

function said(suspension: Suspension | null): string {
  const { container, unmount } = render(
    <NextIntlClientProvider locale="ko" messages={koMessages}>
      <SuspendedNotice suspension={suspension} />
    </NextIntlClientProvider>,
  );
  expect(screen.getByRole("region").getAttribute("aria-label")).toBe(
    koMessages.membership.suspended.title,
  );
  const text = container.textContent ?? "";
  unmount();
  return text;
}

it("정지의 까닭과 저절로 풀리는 날을 알리고, 모르는 까닭은 말하지 않아요", () => {
  const dated = said({ until: "2027-01-31T15:00:00Z", rule: "false_listing" });
  expect(dated).toContain(rule.false_listing);
  expect(dated).toContain("2027년 2월 1일에 저절로 풀려요");
  for (const unknown of [{ until: null, rule: "new_rule" }, { until: null, rule: null }, null]) {
    expect(said(unknown)).toContain(noEnd);
    expect(said(unknown)).not.toContain("까닭");
  }
});
