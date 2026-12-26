import { m2ToPyeong, UNITS } from "@perfectory/korean";
import {
  LISTING_POINT_COLOR,
  LISTING_TAG_LINE_COLOR,
  LISTING_TAG_MUTED_COLOR,
  LISTING_TAG_TEXT_COLOR,
} from "@/lib/map/colors";
import {
  DROP,
  gap,
  LETTER_FONT,
  LINE,
  letters,
  type MapImage,
  type Pads,
  paint,
  plate,
  SHIFT,
  written,
} from "@/lib/map/lettering";

/** What the map draws of a listing, as images made when the map asks for one by name. */
export const LISTING_DOT_IMAGE = "listing-dot";
export const LISTING_DOT_ON_IMAGE = "listing-dot-on";
export const LISTING_TAIL_IMAGE = "listing-tail";
export const LISTING_TAIL_ON_IMAGE = "listing-tail-on";
export const COUNT_IMAGE_PREFIX = "listing-count-";
export const LISTING_PLATE_IMAGE = "listing-plate";
export const LISTING_PLATE_ON_IMAGE = "listing-plate-on";
const LETTER_IMAGE_PREFIX = "listing-letter|";
/** After a line, as wide as the map's shift: the text stands in the middle of its box. */
const GAP_IMAGE = "listing-gap";

/** The words of a tag: a category's name, and what its price is asked for. */
export interface TagWords {
  readonly category: Readonly<Record<string, string>>;
  readonly price: Readonly<Record<"sale" | "rent" | "deposit", string>>;
}

/** What a tag says, by the names a tile's point says it. */
export interface TagFacts {
  readonly category?: string | null | undefined;
  readonly deal_type: string;
  readonly sale_price_krw?: number | null | undefined;
  readonly deposit_krw?: number | null | undefined;
  readonly monthly_rent_krw?: number | null | undefined;
  readonly area_m2?: number | null | undefined;
}

const won = (name: keyof TagFacts) => ["to-number", ["get", name], 0];
/** A sale's price; a lease's rent, or its deposit when it asks no rent. */
const priced = (sale: unknown, rent: unknown, deposit: unknown) => [
  "case",
  ["==", ["get", "deal_type"], "sale"],
  sale,
  [">", won("monthly_rent_krw"), 0],
  rent,
  deposit,
];
const PRICE = priced(won("sale_price_krw"), won("monthly_rent_krw"), won("deposit_krw"));

/** Keeps the points of one listing whose price is known. */
export const HAS_TAG = ["all", ["==", ["get", "count"], 1], [">", PRICE, 0]];

/** The images of the digits of `value`, a whole number of no more than `most`, with its commas. */
const digitsOf = (
  value: unknown,
  most: number,
  letter: (text: unknown) => unknown,
  when: unknown = true,
) =>
  Array.from({ length: most }, (_, nth) => {
    const place = most - 1 - nth;
    const tens = 10 ** place;
    const shown = place === 0 ? when : ["all", when, [">=", value, tens]];
    const digit = letter(["to-string", ["%", ["floor", ["/", value, tens]], 10]]);
    const comma = place > 0 && place % 3 === 0;
    return [["case", shown, digit, ""], ...(comma ? [["case", shown, letter(","), ""]] : [])];
  }).flat();

/**
 * What a point's tag says, 「공장 1,842㎡」 over 「매 38.5억」, by the names of its letters' images: the map's own way to
 * `formatAreaRound` and `formatPriceShort`, for the points of a tile come to no code of ours.
 */
export const tagText = ({ category, price }: TagWords, on: boolean, pyeong: boolean) => {
  const face = (of: Face) => (text: unknown) => [
    "concat",
    `${LETTER_IMAGE_PREFIX}${on ? "on" : ""}|${of}|`,
    text,
  ];
  const [small, asked, big] = [face("what"), face("asked"), face("price")];

  const kind = [
    "match",
    ["to-string", ["get", "category"]],
    ...Object.entries(category).flat(),
    "",
  ];
  const area = ["round", ["*", won("area_m2"), pyeong ? m2ToPyeong(1) : 1]];
  const [hasKind, hasArea] = [
    ["!=", kind, ""],
    [">", won("area_m2"), 0],
  ];
  const what = [
    ["case", hasKind, small(kind), ""],
    ["case", ["all", hasKind, hasArea], small(" "), ""],
    ...digitsOf(area, 8, small, hasArea),
    ["case", hasArea, small(pyeong ? UNITS.pyeong : UNITS.m2), ""],
    GAP_IMAGE,
  ];

  // From 1억 on in 억 to a tenth, from 100만 or a round number of 만 in 만, with what is left in 원.
  const [eok, even] = [
    [">=", PRICE, 1e8],
    ["==", ["%", PRICE, 1e4], 0],
  ];
  const man = ["any", even, [">=", PRICE, 1e6]];
  const tenths = ["round", ["/", PRICE, 1e7]];
  const tenth = ["%", tenths, 10];
  const whole = [
    "case",
    eok,
    ["floor", ["/", tenths, 10]],
    man,
    ["floor", ["/", PRICE, 1e4]],
    PRICE,
  ];
  const hasTenth = ["all", eok, [">", tenth, 0]];
  const hasRest = ["all", ["!", eok], man, ["!", even]];
  const cost = [
    asked(["concat", priced(price.sale, price.rent, price.deposit), " "]),
    ...digitsOf(whole, 6, big),
    ["case", hasTenth, big("."), ""],
    ["case", hasTenth, big(["to-string", tenth]), ""],
    big(["case", eok, "억", man, "만", UNITS.krw]),
    ["case", hasRest, big(" "), ""],
    ...digitsOf(["%", PRICE, 1e4], 4, big, hasRest),
    ["case", hasRest, big(UNITS.krw), ""],
    GAP_IMAGE,
  ];
  return written({ of: what }, { of: cost, on: ["any", hasKind, hasArea] });
};

/** Every letter a tag may hold, to have the page's font fetch them before the first tag is drawn. */
export const tagLetters = ({ category, price }: TagWords) =>
  ["0123456789.,억만원㎡평", ...Object.values(category), ...Object.values(price)].join("");

/** The image called `name`; `null` when it is not one of ours. */
export function listingImage(name: string): MapImage | null {
  if (name === LISTING_DOT_IMAGE) return dot(6, 2);
  if (name === LISTING_DOT_ON_IMAGE) return dot(8, 3);
  if (name === LISTING_TAIL_IMAGE) return tail(false);
  if (name === LISTING_TAIL_ON_IMAGE) return tail(true);
  if (name.startsWith(COUNT_IMAGE_PREFIX))
    return count(Number(name.slice(COUNT_IMAGE_PREFIX.length)));
  if (name === LISTING_PLATE_IMAGE) return box(false);
  if (name === LISTING_PLATE_ON_IMAGE) return box(true);
  if (name === GAP_IMAGE) return gap(2 * SHIFT);
  if (!name.startsWith(LETTER_IMAGE_PREFIX)) return null;
  const [on, face, text = ""] = name.slice(LETTER_IMAGE_PREFIX.length).split("|");
  const { font, color, high, middle } = FACES[face as Face];
  return letters(font, on ? "#ffffff" : color, text, high, middle);
}

/** Room round a shape for its shadow. */
export const SHADOW = 3;
/** Fills the path with a shadow under it, and leaves none for what is drawn next. */
function raise(context: CanvasRenderingContext2D, color: string) {
  context.shadowColor = "rgba(0, 0, 0, 0.2)";
  context.shadowBlur = SHADOW * window.devicePixelRatio;
  context.shadowOffsetY = 1;
  context.fillStyle = color;
  context.fill();
  context.shadowColor = "transparent";
}

function dot(radius: number, edge: number) {
  const size = (radius + edge) * 2;
  return paint(size, size, (context) => {
    context.arc(size / 2, size / 2, radius + edge, 0, Math.PI * 2);
    context.fillStyle = "#ffffff";
    context.fill();
    context.beginPath();
    context.arc(size / 2, size / 2, radius, 0, Math.PI * 2);
    context.fillStyle = LISTING_POINT_COLOR;
    context.fill();
  });
}

/** How many listings a circle must stand for to be the large one. */
export const MANY = 10;

/** `many` in white on its circle: 12, 1.2천. */
function count(many: number) {
  const [across, font] = many < MANY ? [40, 14] : [48, 16];
  const size = across + SHADOW * 2;
  return paint(size, size, (context) => {
    context.arc(size / 2, size / 2, across / 2, 0, Math.PI * 2);
    raise(context, LISTING_POINT_COLOR);
    context.font = `700 ${font}px ${LETTER_FONT}`;
    context.fillStyle = "#ffffff";
    context.textAlign = "center";
    const label = new Intl.NumberFormat("ko", { notation: "compact" }).format(many);
    context.fillText(label, size / 2, size / 2 + 1);
  });
}

/** What a tag is written in. Its last line has the map's own drop under its letters: the text is in the middle of its box. */
const [WHAT, PRICE_LINE] = [
  { high: LINE, middle: 6.5 },
  { high: 17 + 2 * DROP, middle: 8 },
];
const FACES = {
  what: { ...WHAT, font: `500 12px ${LETTER_FONT}`, color: LISTING_TAG_MUTED_COLOR },
  asked: { ...PRICE_LINE, font: `700 14px ${LETTER_FONT}`, color: LISTING_POINT_COLOR },
  price: { ...PRICE_LINE, font: `700 14px ${LETTER_FONT}`, color: LISTING_TAG_TEXT_COLOR },
} as const;
type Face = keyof typeof FACES;

/** From the bottom of a tag down to its listing, and how far across. */
export const TAIL = { width: 14, height: 18 } as const;
/** The point of a tag: it covers the line it hangs from. */
function tail(on: boolean) {
  const { width, height } = TAIL;
  return paint(width, height, (context) => {
    context.moveTo(1, 0);
    context.lineTo(width / 2, height - 1);
    context.lineTo(width - 1, 0);
    context.fillStyle = on ? LISTING_POINT_COLOR : "#ffffff";
    context.fill();
    context.strokeStyle = on ? LISTING_POINT_COLOR : LISTING_TAG_LINE_COLOR;
    context.stroke();
  });
}

/** From the text of a tag to the edge of its box's image, shadow and all. */
export const TAG_PADS = {
  side: 9 + SHADOW - SHIFT,
  top: 5.5 - DROP + SHADOW,
  bottom: 5.5 - DROP + SHADOW,
} as const satisfies Pads;
/** The box of a tag, which stretches around what it says. */
function box(on: boolean) {
  const corner = 8;
  const size = corner * 2 + 4;
  const whole = size + SHADOW * 2;
  return plate(whole, whole, corner + SHADOW, TAG_PADS, (context) => {
    context.roundRect(SHADOW + 0.5, SHADOW + 0.5, size - 1, size - 1, corner);
    raise(context, on ? LISTING_POINT_COLOR : "#ffffff");
    context.strokeStyle = on ? LISTING_POINT_COLOR : LISTING_TAG_LINE_COLOR;
    context.stroke();
  });
}
