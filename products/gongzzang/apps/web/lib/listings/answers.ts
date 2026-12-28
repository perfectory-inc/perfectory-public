/**
 * 매물의 답을 하나씩 묻는 차례와, 답마다 빠진 것. 올리기와 고치기가 같이 써요. 판정은 플랫폼이 하고, 여기 것은 무엇을 더 적으면
 * 되는지 말할 뿐이에요.
 */

import { facilitiesOf } from "@/lib/listings/facilities";
import { type Answers, type SaidAnswers, unpicked } from "@/lib/listings/schema";

export const STEPS = [
  "kind",
  "address",
  "scope",
  "part",
  "price",
  "photo",
  "text",
  "open",
  "facility",
  "check",
] as const;
export type Step = (typeof STEPS)[number];

export const BLANK: Answers = {
  category: null,
  deal_type: null,
  places: [],
  scope: null,
  kept: [],
  sale_price_krw: null,
  deposit_krw: null,
  monthly_rent_krw: null,
  price_negotiable: false,
  terms: {},
  photos: [],
  description: "",
  visibility: "public",
};

/** 이 답에서 물을 것들. 토지는 무엇을 파는지 묻지 않고, 어디인지는 일부일 때만 물어요. */
export const stepsOf = ({ category, scope }: Answers): readonly Step[] =>
  STEPS.filter(
    (step) =>
      !(step === "scope" && category === "land") &&
      !(step === "part" && (category === "land" || scope !== "part")),
  );

/** 빠진 칸과 그 칸에 보일 말(`sell.lacks`). */
export type Lack =
  | "category"
  | "deal_type"
  | "places"
  | "scope"
  | "where"
  | "part"
  | "sale_price"
  | "deposit"
  | "monthly_rent"
  | "lease_free";
export type LackField =
  | "category"
  | "deal_type"
  | "places"
  | "scope"
  | "part"
  | "sale_price_krw"
  | "deposit_krw"
  | "monthly_rent_krw";
export type Lacks = Readonly<Partial<Record<LackField, Lack>>>;

/** 꼭 있어야 하는데 빠진 것. 건축물대장을 아직 못 읽은 주소는 빠진 것이 아니라 기다리는 것이에요. */
export function lacksOf(answers: Answers): Lacks {
  const { category, deal_type, places, scope } = answers;
  const { sale_price_krw: sale, deposit_krw: deposit, monthly_rent_krw: rent } = answers;
  const land = category === "land";
  const open = land || scope !== "part" ? undefined : places.find(unpicked);
  const lease = deal_type === "lease";
  return {
    ...(!category && { category: "category" }),
    ...(!deal_type && { deal_type: "deal_type" }),
    ...(places.length === 0 && { places: "places" }),
    ...(!land && scope === null && { scope: "scope" }),
    ...(open && { part: open.spaces?.length === 0 ? "where" : "part" }),
    ...(deal_type === "sale" && !sale && { sale_price_krw: "sale_price" }),
    ...(lease && deposit === null && { deposit_krw: "deposit" }),
    ...(lease && rent === null && { monthly_rent_krw: "monthly_rent" }),
    // 전세나 보증금 없는 월세는 있어도, 둘 다 없는 임대는 없어요.
    ...(lease && deposit === 0 && rent === 0 && { deposit_krw: "lease_free" }),
  };
}

const ASKED_AT: Readonly<Record<LackField, Step>> = {
  category: "kind",
  deal_type: "kind",
  places: "address",
  scope: "scope",
  part: "part",
  sale_price_krw: "price",
  deposit_krw: "price",
  monthly_rent_krw: "price",
};

/** 아직 답하지 않은 첫 물음. */
export function firstLacking(answers: Answers): Step | undefined {
  const lacking = new Set((Object.keys(lacksOf(answers)) as LackField[]).map((at) => ASKED_AT[at]));
  return STEPS.find((step) => lacking.has(step));
}

/** 다 답했는가. 대장을 기다리는 주소가 있으면 아직이에요. */
export const isSaid = (answers: Answers): answers is SaidAnswers =>
  firstLacking(answers) === undefined && !isUnread(answers);

/** 무엇이 서 있는지 대장이 아직 말하지 않은 주소가 있는가. */
export const isUnread = ({ category, scope, places }: Answers): boolean =>
  category !== "land" && scope !== null && places.some(({ spaces }) => spaces === null);

/** `step` 에 답한 다음의 물음. 적은 것을 고치러 왔으면 그 때문에 빠진 것만 더 묻고 끝이에요. */
export function stepAfter(step: Step, answers: Answers, fixing: boolean): Step {
  if (!fixing) {
    const steps = stepsOf(answers);
    return steps[steps.indexOf(step) + 1] ?? "check";
  }
  // 대장을 기다리는 동안에는 어디를 고를지 아직 몰라요.
  if (answers.scope === "part" && isUnread(answers)) return "part";
  return firstLacking(answers) ?? "check";
}

/** 시설을 하나라도 적었는가. */
export const hasFacilities = ({ places }: Answers): boolean =>
  places.some(
    ({ utilities, spaces }) =>
      Object.keys(utilities).length > 0 ||
      spaces?.some((space) => Object.keys(facilitiesOf(space)).length > 0),
  );

/** 비었지만 없어도 올릴 수 있는 물음인가. */
export function isSpare(step: Step, answers: Answers): boolean {
  if (step === "photo") return answers.photos.length === 0;
  if (step === "text") return answers.description.trim() === "";
  const { management_fee_krw: _priced, ...terms } = answers.terms;
  return step === "facility" && !hasFacilities(answers) && Object.keys(terms).length === 0;
}
