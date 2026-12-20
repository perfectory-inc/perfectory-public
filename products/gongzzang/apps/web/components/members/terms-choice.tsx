"use client";

import { useTranslations } from "next-intl";
import { type ConsentTerms, isRequired } from "@/lib/members/membership";

/**
 * 약관 판마다 동의 칸과 본문. 필수·선택을 밝히고, 제3자 제공 판은 받는 자·목적·항목·기간을, 선택 판은 거부할
 * 권리와 거부했을 때의 결과를 보여요. 맨 위 "모두 동의" 는 선택 판까지 한꺼번에 골라요.
 */
export function TermsChoice({
  terms,
  chosen,
  onChange,
}: {
  readonly terms: readonly ConsentTerms[];
  readonly chosen: ReadonlySet<string>;
  readonly onChange: (next: ReadonlySet<string>) => void;
}): React.ReactElement {
  const t = useTranslations("membership.terms");
  const allChosen = terms.every((version) => chosen.has(version.terms_id));

  function toggle(termsId: string, on: boolean): void {
    const next = new Set(chosen);
    if (on) next.add(termsId);
    else next.delete(termsId);
    onChange(next);
  }

  return (
    <div className="flex flex-col gap-4">
      <label className="flex items-center gap-2 font-semibold text-[var(--color-ink)]">
        <input
          type="checkbox"
          checked={allChosen}
          onChange={(event) =>
            onChange(new Set(event.target.checked ? terms.map((version) => version.terms_id) : []))
          }
        />
        {t("all")}
      </label>
      <ul className="flex flex-col gap-3">
        {terms.map((version) => (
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
                {t(isRequired(version.kind) ? "required" : "optional")} {version.title}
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
            {!isRequired(version.kind) && (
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
        ))}
      </ul>
    </div>
  );
}
