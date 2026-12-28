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
  "advertised",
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
  advertises: null,
};

/** 중개 매물로 나가는 건물인가: 올린 사람만 아는 것 셋을 꼭 말해야 해요(계약의 `advertised`). */
export const isAdvertised = ({ advertises, category }: Answers): boolean =>
  advertises !== null && category !== "land";

/** 물음을 부르는 말의 이름. 중개 매물은 들어갈 수 있는 날을 앞에서 말해, 남은 것은 시설뿐이에요. */
export const wordedAs = <S extends Step>(step: S, answers: Answers): S | "facilityOnly" =>
  step === "facility" && isAdvertised(answers) ? "facilityOnly" : step;

/** 이 답에서 물을 것들. 토지는 무엇을 파는지 묻지 않고, 어디인지는 일부일 때만 물어요. */
export const stepsOf = (answers: Answers): readonly Step[] => {
  const { category, scope } = answers;
  return STEPS.filter(
    (step) =>
      !(step === "scope" && category === "land") &&
      !(step === "part" && (category === "land" || scope !== "part")) &&
      !(step === "advertised" && !isAdvertised(answers)),
  );
};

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
  | "lease_free"
  | "move_in"
  | "available_from"
  | "directions"
  | "toilet_count";
export type LackField =
  | "category"
  | "deal_type"
  | "places"
  | "scope"
  | "part"
  | "sale_price_krw"
  | "deposit_krw"
  | "monthly_rent_krw"
  | "move_in_type"
  | "available_from"
  | "directions"
  | "toilet_count";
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
    ...(isAdvertised(answers) && advertisedLacks(answers)),
  };
}

/** 중개 매물이 꼭 말할 것 가운데 빠진 것. 건물이 여럿이면 하나만 말해도 돼요. */
function advertisedLacks({ terms, places, scope }: Answers): Lacks {
  const spaces = places.flatMap((place) => place.spaces ?? []);
  const unread = places.some((place) => place.spaces === null);
  const says = (field: "directions" | "toilet_count") =>
    unread ||
    spaces.some((space) => {
      const said = facilitiesOf(space)[field];
      return Array.isArray(said) ? said.length > 0 : said !== undefined;
    });
  return {
    // 건물을 적지 않은 옛 매물: 무엇을 내놓는지 고르면 대장이 채워요.
    ...(scope === "unsaid" && !unread && spaces.length === 0 && { scope: "scope" }),
    ...(!terms.move_in_type && { move_in_type: "move_in" }),
    ...(terms.move_in_type === "date_specified" &&
      !terms.available_from && { available_from: "available_from" }),
    ...(!says("directions") && { directions: "directions" }),
    ...(!says("toilet_count") && { toilet_count: "toilet_count" }),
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
  move_in_type: "advertised",
  available_from: "advertised",
  directions: "advertised",
  toilet_count: "advertised",
};

/** 아직 답하지 않은 첫 물음. */
export function firstLacking(answers: Answers): Step | undefined {
  const lacking = new Set((Object.keys(lacksOf(answers)) as LackField[]).map((at) => ASKED_AT[at]));
  return STEPS.find((step) => lacking.has(step));
}

/**
 * 보낼 수 있을 만큼 답했는가. 대장을 기다리는 주소가 있으면 아직이에요. 중개 매물이 꼭 말할 것은 없어도 저장돼요: 이미 나간
 * 매물의 값은 그것 없이도 고쳐요.
 */
export const isSaid = (answers: Answers): answers is SaidAnswers =>
  firstLacking({ ...answers, advertises: null }) === undefined && !isUnread(answers);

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
