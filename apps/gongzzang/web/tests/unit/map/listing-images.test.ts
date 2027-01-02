import { formatPriceShort } from "@perfectory/korean";
import { expect, it } from "vitest";
import { formatAreaRound } from "@/lib/listings/format";
import { type TagFacts, type TagWords, tagLetters, tagText } from "@/lib/map/listing-images";

const WORDS: TagWords = {
  category: { factory: "공장", warehouse: "창고", land: "토지" },
  price: { sale: "매", rent: "월", deposit: "보증금" },
};

type Value = string | number | boolean | null;
/** 지도가 식을 셈하는 법, 이름표가 쓰는 것만. */
function worth(of: unknown, facts: Record<string, unknown>): Value {
  if (!Array.isArray(of)) return of as Value;
  const [name, ...args] = of;
  const at = (nth: number) => worth(args[nth], facts);
  const [one, two] = [() => Number(at(0)), () => Number(at(1))];
  const by: Record<string, () => Value> = {
    get: () => (facts[args[0]] ?? null) as Value,
    "to-number": () => Number(at(0) ?? at(1)),
    "to-string": () => String(at(0) ?? ""),
    "==": () => at(0) === at(1),
    "!=": () => at(0) !== at(1),
    ">": () => one() > two(),
    ">=": () => one() >= two(),
    "!": () => !at(0),
    all: () => args.every((_, nth) => at(nth)),
    any: () => args.some((_, nth) => at(nth)),
    "*": () => one() * two(),
    "/": () => one() / two(),
    "%": () => one() % two(),
    floor: () => Math.floor(one()),
    round: () => Math.round(one()),
    concat: () => args.map((_, nth) => at(nth)).join(""),
    case: () => {
      const nth = args.findIndex((_, i) => i % 2 === 0 && (i === args.length - 1 || at(i)));
      return at(nth === args.length - 1 ? nth : nth + 1);
    },
    match: () => {
      const nth = args.findIndex(
        (label, i) => i % 2 === 1 && i < args.length - 1 && label === at(0),
      );
      return at(nth < 0 ? args.length - 1 : nth + 1);
    },
  };
  const how = by[name];
  if (!how) throw new Error(`the map's ${name} is not known here`);
  return how();
}
/** 이름표에 놓이는 그림들이 이어서 하는 말. */
const readOf = (facts: TagFacts, pyeong = false) =>
  tagText(WORDS, false, pyeong)
    .filter(Array.isArray)
    .map((part) => (part[0] === "image" ? worth(part[1], { ...facts }) : worth(part, { ...facts })))
    .filter((said) => said !== "listing-gap")
    .map((said) => String(said).split("|").at(-1))
    .join("");

const PRICES = [
  1, 45, 800, 9_999, 10_000, 450_000, 612_300, 999_999, 1_000_000, 1_234_567, 4_200_000, 18_500_000,
  34_567_800, 99_990_000, 99_999_999, 100_000_000, 104_900_000, 105_000_000, 385_000_000,
  3_850_000_000, 99_960_000_000, 123_450_000_000, 1_234_500_000_000,
];
it.each(PRICES)("writes %i won as the list does", (won) => {
  const sale = readOf({ deal_type: "sale", sale_price_krw: won });
  expect(sale).toBe(`매 ${formatPriceShort(won)}`);
});

it.each([0.4, 9.5, 330.5, 1842.4, 33_057.85, 1_234_567])(
  "writes %d ㎡ as the list does",
  (area_m2) => {
    const facts = { category: "factory", area_m2, deal_type: "sale", sale_price_krw: 1e8 };
    expect(readOf(facts)).toBe(`공장 ${formatAreaRound(area_m2, false)}\n매 1억`);
    expect(readOf(facts, true)).toBe(`공장 ${formatAreaRound(area_m2, true)}\n매 1억`);
  },
);

it("says a lease's rent, or its deposit where it asks none, and leaves out what is not known", () => {
  const lease = { category: "land", deal_type: "lease", deposit_krw: 50_000_000 };
  expect(readOf({ ...lease, monthly_rent_krw: 4_200_000 })).toBe("토지\n월 420만");
  expect(readOf({ ...lease, category: null, area_m2: 0 })).toBe("보증금 5,000만");
  expect(readOf({ ...lease, category: "someday", area_m2: 10 })).toBe("10㎡\n보증금 5,000만");
});

it("has the font fetch every letter it writes with", () => {
  const letters = tagLetters(WORDS);
  for (const won of PRICES)
    for (const letter of formatPriceShort(won).replaceAll(" ", ""))
      expect(letters).toContain(letter);
});
