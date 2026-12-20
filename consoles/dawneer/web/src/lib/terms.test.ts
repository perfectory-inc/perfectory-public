import { describe, expect, it } from "vitest";

import type { ConsentTerms } from "../api/client";
import { koreaToday, mayApprove, termsStatuses } from "./terms";

const version = (
  terms_id: string,
  kind: ConsentTerms["kind"],
  effective_from: string,
): ConsentTerms => ({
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

  it("counts the day in Korea", () => {
    expect(koreaToday(new Date("2026-12-20T16:00:00Z"))).toBe("2026-12-21");
  });

  it("lets only another staff member approve an undecided draft, never the import", () => {
    const draft = (written_by: string, decision: "approved" | "withdrawn" | null = null) => ({
      draft_id: "00000000-0000-5000-8000-000000000001",
      revision: 1,
      version: version("tos-next", "terms_of_service", "2027-01-10"),
      written_by,
      written_at: "2026-12-20T00:00:00Z",
      decision,
      decided_by: null,
      decided_at: null,
    });
    expect(mayApprove(draft("writer"), "approver")).toBe(true);
    expect(mayApprove(draft("approver"), "approver")).toBe(false);
    expect(mayApprove(draft("import"), "approver")).toBe(false);
    expect(mayApprove(draft("writer", "withdrawn"), "approver")).toBe(false);
  });
});
