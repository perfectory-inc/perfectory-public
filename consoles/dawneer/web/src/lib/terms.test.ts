import { describe, expect, it } from "vitest";

import type { ConsentTerms } from "../api/client";
import { changedLines, koreaToday, termsStatuses } from "./terms";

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

  it("counts the day in Korea", () => {
    expect(koreaToday(new Date("2026-12-20T16:00:00Z"))).toBe("2026-12-21");
  });
});
