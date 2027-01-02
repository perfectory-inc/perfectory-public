import { DEAL_INKS } from "@/lib/map/colors";
import {
  gap,
  LETTER_FONT,
  LINE,
  letters,
  letterWidth,
  type MapImage,
  type Pads,
  plate,
  SHIFT,
} from "@/lib/map/lettering";

/** One price: 「호실 2.8억」 over 「26.09 · 3건」. */
export interface PriceTag {
  readonly what: string;
  readonly value: string;
  readonly below: string;
  /** The parcel is worked out, not given by the source: a dashed edge. */
  readonly guessed?: boolean;
  /** How long ago: the older, the paler. */
  readonly age: 0 | 1 | 2;
}
/** A region with a line for each kind: kinds are never mixed into one price. */
export interface TownTag {
  readonly name: string;
  readonly rows: readonly (readonly [what: string, value: string, count: string])[];
}
export type DealTag = PriceTag | TownTag;

/** A tag as the map writes it: a box stretched under the images of its letters (`lettering.ts`). */
export interface DealWriting {
  /** Its size on the map, in CSS pixels. */
  readonly width: number;
  readonly height: number;
  readonly plate: string;
  /** The names of the images of each line, one after another. */
  readonly lines: readonly (readonly string[])[];
}
export const dealWriting = (tag: DealTag): DealWriting => ("rows" in tag ? town(tag) : price(tag));

interface Piece {
  readonly width: number;
  readonly draw: () => MapImage | null;
}
/** Every image named so far. */
const pieces = new Map<string, Piece>();
export const pieceImage = (name: string) => pieces.get(name)?.draw() ?? null;
function named(name: string, piece: () => Piece): string {
  if (!pieces.has(name)) pieces.set(name, piece());
  return name;
}
const longOf = (names: readonly string[]) =>
  names.reduce((sum, name) => sum + (pieces.get(name)?.width ?? 0), 0);

const SMALL = `500 11px ${LETTER_FONT}`;
const big = (weight: number) => `${weight} 13px ${LETTER_FONT}`;
/** What an amount is written with beside its digits. */
const AMOUNT = ".,-·억만천원";
/** Has the page's font fetch what `said` is written with, by every weight a price is written in. */
export const dealLetters = (said: string): Promise<unknown> => {
  const letters = [...new Set(said + AMOUNT)].join("");
  const fonts = [SMALL, ...DEAL_INKS.map(({ weight }) => big(weight))];
  return Promise.all(fonts.map((font) => document.fonts.load(font, letters))).catch(() => []);
};

type Ink = PriceTag["age"];
/** A text in the page's font: every digit and its marks an image each, and what is between them one. */
function text(face: "small" | "big", age: Ink, said: string): string[] {
  const { text, muted, weight } = DEAL_INKS[age];
  const [font, color] = face === "small" ? [SMALL, muted] : [big(weight), text];
  return (said.match(/[\d.,]|[^\d.,]+/g) ?? []).map((part) =>
    named(`deal|${face}|${age}|${part}`, () => ({
      width: letterWidth(font, part),
      draw: () => letters(font, color, part, LINE, LINE / 2 + 0.5),
    })),
  );
}
const space = (wide: number, high = 1) => {
  const width = Math.max(1, Math.round(wide));
  return named(`deal|gap|${width}|${high}`, () => ({ width, draw: () => gap(width, high) }));
};

const CORNER = 8;
/** A white box, quieter than a listing's tag: a thin grey line and no shadow. */
const box = (age: Ink, dashed: boolean, pads: Pads) =>
  named(`deal|plate|${age}|${dashed}|${pads.top}`, () => {
    // A dash stretches with the box: drawn about as large as most prices are.
    const [width, height] = dashed ? [90, 36] : [CORNER * 3, CORNER * 3];
    const draw = () =>
      plate(width, height, CORNER, pads, (pen) => {
        pen.roundRect(0.5, 0.5, width - 1, height - 1, 6);
        pen.fillStyle = "#ffffff";
        pen.fill();
        pen.strokeStyle = DEAL_INKS[age].line;
        if (dashed) pen.setLineDash([3, 2]);
        pen.stroke();
      });
    return { width, draw };
  });
/** The lines of a tag in its box, each with room at its end for the map's shift. */
function boxed(age: Ink, dashed: boolean, pads: Pads, high: number, said: string[][]): DealWriting {
  const lines = said.map((line) => [...line, space(2 * SHIFT)]);
  return {
    width: Math.max(...lines.map(longOf)) + 2 * pads.side,
    height: lines.length * high + pads.top + pads.bottom,
    plate: box(age, dashed, pads),
    lines,
  };
}

function price({ what, value, below, guessed = false, age }: PriceTag): DealWriting {
  const head = what ? [...text("small", age, what), space(4)] : [];
  const lines = [[...head, ...text("big", age, value)], text("small", age, below)];
  return boxed(age, guessed, { side: 7 - SHIFT, top: 5, bottom: 3 }, LINE, lines);
}

function town({ name, rows }: TownTag): DealWriting {
  const high = 17;
  const cells = rows.map(([what, value, count]) => ({
    what: text("small", 0, what),
    value: text("big", 0, value),
    count: text("small", 0, count),
  }));
  const widest = (of: "what" | "value" | "count") =>
    Math.max(...cells.map((cell) => longOf(cell[of])));
  const [whats, values, counts] = [widest("what"), widest("value"), widest("count")];
  const title = text("small", 0, name);
  const inner = Math.max(whats + values + counts + 14, longOf(title));
  const lines = [
    [...title, space(inner - longOf(title), high)],
    ...cells.map(({ what, value, count }) => [
      ...what,
      space(inner - counts - 6 - longOf(value) - longOf(what), high),
      ...value,
      space(6 + counts - longOf(count), high),
      ...count,
    ]),
  ];
  return boxed(0, false, { side: 8 - SHIFT, top: 3, bottom: 6 }, high, lines);
}
