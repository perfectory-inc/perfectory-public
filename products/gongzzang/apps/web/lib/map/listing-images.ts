import { formatPriceShort } from "@perfectory/korean";
import { formatAreaRound } from "@/lib/listings/format";
import {
  LISTING_POINT_COLOR,
  LISTING_TAG_LINE_COLOR,
  LISTING_TAG_MUTED_COLOR,
  LISTING_TAG_TEXT_COLOR,
} from "@/lib/map/colors";

/**
 * What the map draws of a listing, as images made when the map asks for one by name: Naver's map style has no glyphs,
 * so no layer of ours can write text.
 */
export const LISTING_DOT_IMAGE = "listing-dot";
export const LISTING_DOT_ON_IMAGE = "listing-dot-on";
export const LISTING_TAIL_IMAGE = "listing-tail";
export const LISTING_TAIL_ON_IMAGE = "listing-tail-on";
export const COUNT_IMAGE_PREFIX = "listing-count-";
const TAG_IMAGE_PREFIX = "listing-tag|";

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

/** The name of a point's tag, which says all that is written on it. */
export const tagImage = (on: boolean, pyeong: boolean) => [
  "concat",
  `${TAG_IMAGE_PREFIX}${on ? "on" : ""}|${pyeong ? "pyeong" : ""}|`,
  ["to-string", ["get", "category"]],
  "|",
  ["to-string", ["get", "area_m2"]],
  "|",
  priced("sale", "rent", "deposit"),
  "|",
  ["to-string", PRICE],
];

/** Every letter a tag may hold, to have the page's font fetch them before the first tag is drawn. */
export const tagLetters = ({ category, price }: TagWords) =>
  ["0123456789.,억만㎡평", ...Object.values(category), ...Object.values(price)].join("");

export const LISTING_FONT = '"Pretendard Variable", Pretendard, sans-serif';

export interface MapImage {
  readonly image: ImageData;
  readonly pixelRatio: number;
}

/** The image called `name`; `null` when it is not one of ours. */
export function listingImage(name: string, words: TagWords): MapImage | null {
  if (name === LISTING_DOT_IMAGE) return dot(6, 2);
  if (name === LISTING_DOT_ON_IMAGE) return dot(8, 3);
  if (name === LISTING_TAIL_IMAGE) return tail(false);
  if (name === LISTING_TAIL_ON_IMAGE) return tail(true);
  if (name.startsWith(COUNT_IMAGE_PREFIX))
    return count(Number(name.slice(COUNT_IMAGE_PREFIX.length)));
  if (!name.startsWith(TAG_IMAGE_PREFIX)) return null;
  const [on, pyeong, category = "", area, asked, price] = name
    .slice(TAG_IMAGE_PREFIX.length)
    .split("|");
  const what = [
    words.category[category],
    Number(area) > 0 && formatAreaRound(Number(area), pyeong !== ""),
  ];
  return tag({
    on: on !== "",
    what: what.filter(Boolean).join(" "),
    asked: words.price[asked as keyof TagWords["price"]],
    price: formatPriceShort(Number(price)),
  });
}

/** Draws on `width` × `height` CSS pixels, as sharp as the screen shows them. */
function paint(
  width: number,
  height: number,
  draw: (context: CanvasRenderingContext2D) => void,
): MapImage | null {
  const pixelRatio = window.devicePixelRatio > 2 ? 3 : 2;
  const canvas = document.createElement("canvas");
  canvas.width = width * pixelRatio;
  canvas.height = height * pixelRatio;
  const context = canvas.getContext("2d");
  if (!context) return null;
  context.scale(pixelRatio, pixelRatio);
  context.textBaseline = "middle";
  draw(context);
  return { image: context.getImageData(0, 0, canvas.width, canvas.height), pixelRatio };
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
    context.font = `700 ${font}px ${LISTING_FONT}`;
    context.fillStyle = "#ffffff";
    context.textAlign = "center";
    const label = new Intl.NumberFormat("ko", { notation: "compact" }).format(many);
    context.fillText(label, size / 2, size / 2 + 1);
  });
}

const WHAT_FONT = `500 12px ${LISTING_FONT}`;
const PRICE_FONT = `700 14px ${LISTING_FONT}`;
const [SIDE, TOP, WHAT_LINE, PRICE_LINE, BOTTOM, CORNER] = [9, 5, 14, 17, 6, 8] as const;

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

interface Tag {
  readonly on: boolean;
  /** 「공장 1,842㎡」 */
  readonly what: string;
  readonly asked: string;
  readonly price: string;
}

/** A tag of two lines. */
function tag({ on, what, asked, price }: Tag) {
  const measure = document.createElement("canvas").getContext("2d");
  if (!measure) return null;
  const long = (font: string, text: string) => {
    measure.font = font;
    return measure.measureText(text).width;
  };
  const askedWidth = long(PRICE_FONT, `${asked} `);
  const inner = Math.max(long(WHAT_FONT, what), askedWidth + long(PRICE_FONT, price));
  const width = Math.ceil(inner) + SIDE * 2;
  const whatLine = what ? WHAT_LINE : 0;
  const height = TOP + whatLine + PRICE_LINE + BOTTOM;
  return paint(width + SHADOW * 2, height + SHADOW * 2, (context) => {
    context.translate(SHADOW, SHADOW);
    context.roundRect(0.5, 0.5, width - 1, height - 1, CORNER);
    raise(context, on ? LISTING_POINT_COLOR : "#ffffff");
    context.strokeStyle = on ? LISTING_POINT_COLOR : LISTING_TAG_LINE_COLOR;
    context.stroke();
    const write = (font: string, color: string, text: string, x: number, y: number) => {
      context.font = font;
      context.fillStyle = on ? "#ffffff" : color;
      context.fillText(text, x, y);
    };
    write(WHAT_FONT, LISTING_TAG_MUTED_COLOR, what, SIDE, TOP + whatLine / 2);
    const second = TOP + whatLine + PRICE_LINE / 2;
    write(PRICE_FONT, LISTING_POINT_COLOR, asked, SIDE, second);
    write(PRICE_FONT, LISTING_TAG_TEXT_COLOR, price, SIDE + askedWidth, second);
  });
}
