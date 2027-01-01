/**
 * How a tag is written on the map. Naver's map style has no glyphs, so its letters are images, each shared by every tag
 * it is in: an image of a whole tag serves that tag alone, and as many pile up as there are listings and prices seen,
 * until the map stops for each and the page dies.
 */

/** How high a line is: for the map, the size of its text. */
export const LINE = 14;
export const LETTER_FONT = '"Pretendard Variable", Pretendard, sans-serif';

export interface MapImage {
  readonly image: ImageData;
  readonly pixelRatio: number;
  /** Where the map may stretch it, across and down, and where in it the text stands. */
  readonly stretchX?: readonly (readonly [number, number])[];
  readonly stretchY?: readonly (readonly [number, number])[];
  readonly content?: readonly [left: number, top: number, right: number, bottom: number];
}

/** How many of an image's pixels make a CSS pixel. */
const sharpness = () => (window.devicePixelRatio > 2 ? 3 : 2);
/** Draws on `width` × `height` CSS pixels, as sharp as the screen shows them. */
export function paint(
  width: number,
  height: number,
  draw: (context: CanvasRenderingContext2D) => void,
): MapImage | null {
  const pixelRatio = sharpness();
  const canvas = document.createElement("canvas");
  canvas.width = Math.round(width * pixelRatio);
  canvas.height = Math.round(height * pixelRatio);
  // It is read back as soon as it is drawn: kept off the graphics card, whose answer waits for all it has yet to draw.
  const context = canvas.getContext("2d", { willReadFrequently: true });
  if (!context) return null;
  context.scale(pixelRatio, pixelRatio);
  context.textBaseline = "middle";
  draw(context);
  return { image: context.getImageData(0, 0, canvas.width, canvas.height), pixelRatio };
}

let ruler: CanvasRenderingContext2D | null | undefined;
/** How wide the image of `text` is, in CSS pixels: whole ones of its own, or the letters after it would blur. */
export function letterWidth(font: string, text: string): number {
  ruler ??= document.createElement("canvas").getContext("2d");
  if (!ruler) return 0;
  ruler.font = font;
  return Math.max(1, Math.round(ruler.measureText(text).width * sharpness())) / sharpness();
}
/** A digit, a mark or a word, its middle at `middle` of the `high` image. */
export const letters = (font: string, color: string, text: string, high: number, middle: number) =>
  paint(letterWidth(font, text), high, (context) => {
    context.font = font;
    context.fillStyle = color;
    context.fillText(text, 0, middle);
  });
/** Nothing, so wide: a line is as high as the highest in it. */
export const gap = (width: number, high = 1) => paint(width, high, () => {});

/** The room of a box around its text. */
export interface Pads {
  readonly side: number;
  readonly top: number;
  readonly bottom: number;
}
/** The map draws an image in a text this far to the right of where it counts it, and below. */
export const [SHIFT, DROP] = [0.5, 2.5] as const;
/** A box of `width` × `height` that stretches around a text, all but its corners. */
export function plate(
  width: number,
  height: number,
  corner: number,
  { side, top, bottom }: Pads,
  draw: (context: CanvasRenderingContext2D) => void,
): MapImage | null {
  const made = paint(width, height, draw);
  if (!made) return null;
  const at = (px: number) => px * made.pixelRatio;
  // What stretches is never wider than the text, or it would grow by more than the text does.
  const [across, down] = [Math.max(corner, side), Math.max(corner, top, bottom)];
  return {
    ...made,
    stretchX: [[at(across), at(width - across)]],
    stretchY: [[at(down), at(height - down)]],
    content: [at(side), at(top), at(width - side), at(height - bottom)],
  };
}

/** The map's expression for a text of lines, each the names of its images one after another: an empty one is no image. */
export const written = (
  ...lines: readonly { readonly of: readonly unknown[]; readonly on?: unknown }[]
) => [
  "format",
  ...lines.flatMap(({ of, on = true }, nth) => [
    ...(nth > 0 ? [["case", on, "\n", ""], {}] : []),
    ...of.flatMap((name) => [["image", name], {}]),
  ]),
];
