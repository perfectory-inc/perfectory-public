import { cleanup, render } from "@testing-library/react";
import { NextIntlClientProvider, useTranslations } from "next-intl";
import { afterEach, expect, it, vi } from "vitest";
import { KnownWords } from "@/lib/i18n/known-words";
import { words } from "@/lib/i18n/words";

afterEach(cleanup);

/** 서버가 화면보다 먼저 배운 값. */
const NEW = "brand_new" as "open";

function Standing({ of }: { of: "open" }) {
  const card = useTranslations("me.card");
  const deals = useTranslations("deals");
  return (
    <p>
      {card(`standing.${of}`)}/{deals(`status.buy.${of as string as "ended"}.what`)}
    </p>
  );
}

it("모르는 값에는 글의 이름 대신 알 수 없음이라 하고, 설명은 비운다", () => {
  const { container, rerender } = render(<Shown of={NEW} />);
  expect(container.textContent).toBe(`${words.common.unknown}/`);
  rerender(<Shown of="open" />);
  expect(container.textContent).toContain(words.me.card.standing.open);
});

function Shown({ of }: { of: "open" }) {
  return (
    <NextIntlClientProvider locale="ko" messages={words} onError={vi.fn()}>
      <KnownWords>
        <Standing of={of} />
      </KnownWords>
    </NextIntlClientProvider>
  );
}
