/** The sources add values and kinds of things before the page knows them: each takes its own line away, never the rest. */

import { cleanup, screen } from "@testing-library/react";
import { expect, it } from "vitest";
import type { Parcel, Unit } from "@/lib/parcels/parcel";
import { answerOf, choicesOf } from "@/tests/documents";
import { folded, renderFound, unfold } from "@/tests/parcel-panel";
import { PNU, placeOf } from "@/tests/parcels";
import { words } from "@/tests/show";

const NEW = "처음 보는 값";
const CASE = "20990130000001";
const LATER = "2099-01-13T01:00:00Z";

/** A parcel with one of everything, and `said` by every field of that name. */
const landWith = (said: object = {}): Parcel => {
  const { instead_of: _, ...land } = answerOf("Parcel", {
    place_id: placeOf(PNU),
    pnu: PNU,
    lot: "12-3",
    region: "가가시 나나구 다다동",
    register_pk: "99999-1",
    case_no: CASE,
    cltr_mng_no: "X-0001",
    bid_ends_at: LATER,
    settled: false,
    cancelled: false,
    ...said,
  }) as Parcel;
  return land;
};
const unitsWith = (said: object = {}) =>
  (answerOf("UnitsSection", { register_pk: "99999-1", ...said }) as { value: readonly Unit[] })
    .value;

/** Every panel of a parcel, by what follows its name, and a word each shows whatever is new. */
const PANELS = [
  ["parcel", undefined, "다다동 12-3"],
  ["trades", undefined, words.find.trades.notice],
  ["building", "99999-1", words.find.building.register],
  ["sale", `court-${CASE}-1`, words.find.sale.title.days],
  ["sale", "onbid-X-0001", words.find.sale.title.days],
] as const;

/** What a parcel with one of everything folds. */
const FOLDED = ["지난 경매 결과", "땅", "건물", "규제", "전기 · 가스", "등록공장", "인허가 · 멸실"];

/** Opens each panel of `land`, and everything folded in the parcel's own. */
function shows(land: Parcel, units: readonly Unit[] = unitsWith()) {
  for (const [panel, of, word] of PANELS) {
    renderFound(panel, land, of, { units });
    expect(screen.getAllByText(word).length, `${panel} ${of}`).toBeGreaterThan(0);
    if (panel === "parcel") {
      expect(folded()).toEqual(expect.arrayContaining(FOLDED));
      for (const title of folded()) unfold(title ?? "");
    }
    cleanup();
  }
}

it("has a line for everything the sources say now", () => shows(landWith()));

it.each(
  [...new Set([...choicesOf("Parcel"), ...choicesOf("UnitsSection")])].filter(
    (name) => name !== "state",
  ),
)("shows the rest when %s has a value it does not know", (name) =>
  shows(landWith({ [name]: NEW }), unitsWith({ [name]: NEW })),
);

it("shows the rest when a kind of thing, or how one stands, is new", () => {
  const { sections, ...land } = landWith();
  const more = { ...sections, something_new: { state: "given", value: { told: NEW } } };
  shows({ ...land, sections: more } as Parcel);
  const energy = { state: NEW };
  renderFound("parcel", { ...land, sections: { ...sections, energy } } as unknown as Parcel);
  expect(screen.getByRole("heading", { name: "다다동 12-3" })).toBeVisible();
});
