import { render, screen } from "@testing-library/react";
import { NextIntlClientProvider } from "next-intl";
import { expect, it } from "vitest";

import { IdentityGate } from "@/components/members/identity-gate";
import koMessages from "@/lib/i18n/ko.json";
import { parseMembership } from "@/lib/members/membership";

const terms = { action: "membership", published: true, required: [], offered: [] };
const membership = {
  state: "member",
  identity_verified: true,
  suspension: null,
  may_return_until: null,
};

it.each([
  ["cannot start", { ...terms, identity_ready: false }, false],
  ["can start", { ...terms, identity_ready: true }, true],
  ["is not spoken of", terms, true],
])("shows the form unless the service says 본인인증 cannot start: it %s", (_, answer, open) => {
  const ready = parseMembership({ ...membership, terms: answer }).terms.identity_ready;
  render(
    <NextIntlClientProvider locale="ko" messages={koMessages}>
      <IdentityGate ready={ready}>
        <button type="button">신청</button>
      </IdentityGate>
    </NextIntlClientProvider>,
  );
  expect(screen.queryByRole("button") !== null).toBe(open);
  expect(screen.queryByText(/본인인증 준비 중/) === null).toBe(open);
});
