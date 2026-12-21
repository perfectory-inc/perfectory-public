"use client";

import { useTranslations } from "next-intl";
import type { ConsentAction, ConsentTerms } from "@/lib/members/membership";

/**
 * 한 행동의 판마다 동의 칸과 본문. 필수 판은 위에 모아 "모두 동의" 로 한꺼번에 고르고, 선택 판은 아래에 따로 두어
 * 처음엔 고르지 않은 채로 보여요(따로 받는 선택 동의). 제3자 제공 판은 받는 자·목적·항목·기간을, 선택 판은 거부할
 * 권리와 거부했을 때의 결과를 보여요.
 */
export function TermsChoice({
  terms,
  chosen,
  onChange,
}: {
  readonly terms: ConsentAction;
  readonly chosen: ReadonlySet<string>;
  readonly onChange: (next: ReadonlySet<string>) => void;
}): React.ReactElement {
  const t = useTranslations("membership.terms");
  const allRequired = terms.required.every((version) => chosen.has(version.terms_id));

  function toggle(termsId: string, on: boolean): void {
    const next = new Set(chosen);
    if (on) next.add(termsId);
    else next.delete(termsId);
    onChange(next);
  }

  function chooseAllRequired(on: boolean): void {
    const next = new Set(chosen);
    for (const version of terms.required) {
      if (on) next.add(version.terms_id);
      else next.delete(version.terms_id);
    }
    onChange(next);
  }

  const item = (version: ConsentTerms, required: boolean) => (
    <li
      key={version.terms_id}
      className="rounded-[var(--radius-md)] border border-[var(--color-hairline)] px-4 py-3 text-sm"
    >
      <label className="flex items-center gap-2 text-[var(--color-ink)]">
        <input
          type="checkbox"
          checked={chosen.has(version.terms_id)}
          onChange={(event) => toggle(version.terms_id, event.target.checked)}
        />
        <span className="font-medium">
          {t(required ? "required" : "optional")} {version.title}
        </span>
      </label>
      {version.recipients.length > 0 && (
        <ul className="mt-2 flex flex-col gap-1 text-[var(--color-muted)]">
          {version.recipients.map((recipient) => (
            <li key={recipient.recipient_id}>
              {t("recipient", {
                name: recipient.name,
                purpose: recipient.purpose,
                items: recipient.items.join(", "),
                retention: recipient.retention,
              })}
            </li>
          ))}
        </ul>
      )}
      {!required && (
        <p className="mt-2 text-[var(--color-muted)]">
          {version.refusal_right} {version.refusal_consequence}
        </p>
      )}
      <details className="mt-2">
        <summary className="cursor-pointer text-[var(--color-muted)]">{t("body")}</summary>
        <div className="mt-2 max-h-64 overflow-y-auto whitespace-pre-wrap text-[var(--color-ink)]">
          {version.body}
        </div>
      </details>
    </li>
  );

  return (
    <div className="flex flex-col gap-6">
      {terms.required.length > 0 && (
        <section className="flex flex-col gap-3">
          <label className="flex items-center gap-2 font-semibold text-[var(--color-ink)]">
            <input
              type="checkbox"
              checked={allRequired}
              onChange={(event) => chooseAllRequired(event.target.checked)}
            />
            {t("allRequired")}
          </label>
          <ul className="flex flex-col gap-3">
            {terms.required.map((version) => item(version, true))}
          </ul>
        </section>
      )}
      {terms.offered.length > 0 && (
        <section className="flex flex-col gap-3">
          <h2 className="text-sm font-semibold text-[var(--color-ink)]">{t("offered")}</h2>
          <ul className="flex flex-col gap-3">
            {terms.offered.map((version) => item(version, false))}
          </ul>
        </section>
      )}
    </div>
  );
}
