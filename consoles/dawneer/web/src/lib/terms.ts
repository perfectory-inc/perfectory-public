// The terms versions screen: which version of each kind is in effect, which are announced, which are past.

import type { ConsentTerms } from "../api/client";

export const TERMS_KIND_LABEL: Record<ConsentTerms["kind"], string> = {
  terms_of_service: "이용약관",
  privacy_policy: "개인정보 수집·이용",
  third_party: "제3자 제공",
  marketing: "마케팅 수신",
};

export type TermsStatus = "announced" | "current" | "past";

export const TERMS_STATUS_LABEL: Record<TermsStatus, string> = {
  announced: "시행 예정",
  current: "시행 중",
  past: "지난 판",
};

/**
 * Each version's status on `today` (`YYYY-MM-DD`, KST): of a kind, the latest version effective by today is current,
 * later ones are announced and earlier ones past — the member service's own rule (`consent_terms_current`).
 */
export function termsStatuses(versions: readonly ConsentTerms[], today: string): Map<string, TermsStatus> {
  const current = new Map<string, ConsentTerms>();
  for (const version of versions) {
    if (version.effective_from > today) continue;
    const held = current.get(version.kind);
    if (!held || version.effective_from > held.effective_from) current.set(version.kind, version);
  }
  return new Map(
    versions.map((version) => [
      version.terms_id,
      version.effective_from > today
        ? "announced"
        : current.get(version.kind)?.terms_id === version.terms_id
          ? "current"
          : "past",
    ]),
  );
}

/** What a draft changes against the version in effect: the text lines only one of them has, in order. A moved line is
 * not a change. */
export function changedLines(
  before: ConsentTerms | undefined,
  after: ConsentTerms,
): { gone: string[]; added: string[] } {
  const lines = (terms: ConsentTerms | undefined) =>
    terms
      ? [
          terms.title,
          ...terms.body.split("\n"),
          terms.refusal_right,
          terms.refusal_consequence,
          ...terms.recipients.map((recipient) => `제공받는 자: ${[recipient.name, recipient.purpose, recipient.items.join(", "), recipient.retention].join(" / ")}`),
        ]
          .map((line) => line.trim())
          .filter(Boolean)
      : [];
  const old = lines(before);
  const now = lines(after);
  return {
    gone: old.filter((line) => !now.includes(line)),
    added: now.filter((line) => !old.includes(line)),
  };
}

/** A third-party version always asks again and names who receives; no other kind has a recipient. */
export const asSent = (version: ConsentTerms): ConsentTerms =>
  version.kind === "third_party" ? { ...version, major: true } : { ...version, recipients: [] };

/** Whether the member service would take the version: its own rules (`consent_terms_draft`), and no recipient half-written. */
export function whole({ terms_id, title, body, effective_from, kind, recipients }: ConsentTerms): boolean {
  const written = (text: string) => text.trim() !== "";
  return (
    /^[a-z0-9][a-z0-9-]{0,62}$/.test(terms_id) &&
    [title, body, effective_from].every(written) &&
    (kind !== "third_party" ||
      (recipients.length > 0 &&
        recipients.every((one) => [one.recipient_id, one.name, one.purpose, one.retention, ...one.items].every(written) && one.items.length > 0)))
  );
}
