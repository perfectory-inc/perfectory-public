import { describe, expect, it } from "vitest";

import type { ConsentTerms } from "../api/client";
import { koreaToday, termsStatuses } from "./terms";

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
});
