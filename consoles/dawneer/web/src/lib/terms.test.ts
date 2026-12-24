import { describe, expect, it } from "vitest";

import type { ConsentTerms } from "../api/client";
import { asSent, changedLines, termsStatuses, whole } from "./terms";

const version = (terms_id: string, kind: ConsentTerms["kind"], effective_from: string): ConsentTerms => ({
  terms_id,
  kind,
  effective_from,
  title: terms_id,
  major: true,
  body: "본문",
  recipients: [],
  refusal_right: "",
  refusal_consequence: "",
});

describe("terms versions", () => {
  it("marks the latest version effective by today current, later ones announced, earlier ones past", () => {
    const statuses = termsStatuses(
      [
        version("tos-next", "terms_of_service", "2027-01-10"),
        version("tos-now", "terms_of_service", "2026-12-01"),
        version("tos-old", "terms_of_service", "2026-05-08"),
        version("mk-now", "marketing", "2026-05-08"),
      ],
      "2026-12-20",
    );
    expect(Object.fromEntries(statuses)).toEqual({
      "tos-next": "announced",
      "tos-now": "current",
      "tos-old": "past",
      "mk-now": "current",
    });
  });

  it("shows the lines only one of the draft and the version in effect has", () => {
    const now = {
      ...version("tos-now", "terms_of_service", "2026-12-01"),
      title: "이용약관",
      body: "제1조\n\n옛 조항",
    };
    const next = { ...now, terms_id: "tos-next", body: "제1조\n새 조항" };
    expect(changedLines(now, next)).toEqual({
      gone: ["옛 조항"],
      added: ["새 조항"],
    });
    expect(changedLines(undefined, next).gone).toEqual([]);
  });

  it("is whole with recipients exactly when it is given to a third party", () => {
    const recipient = { recipient_id: "one", name: "보기회사", purpose: "안내", items: ["이름"], retention: "1년" };
    const terms = version("tp-1", "third_party", "2026-12-01");
    expect(whole(terms)).toBe(false);
    expect(whole({ ...terms, recipients: [recipient] })).toBe(true);
    expect(whole({ ...terms, recipients: [{ ...recipient, purpose: " " }] })).toBe(false);
    expect(whole({ ...terms, terms_id: "판 1", recipients: [recipient] })).toBe(false);
    expect(asSent({ ...terms, major: false, recipients: [recipient] })).toMatchObject({ major: true, recipients: [recipient] });
    expect(asSent({ ...terms, kind: "marketing", recipients: [recipient] }).recipients).toEqual([]);
  });
});
