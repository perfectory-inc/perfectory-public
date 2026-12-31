/** Where a place is on the web map of the whole world, whose width and height are one: from its left, and from its top. */
export const toWorld = ([lon, lat]: readonly [lon: number, lat: number]) =>
  [(lon + 180) / 360, 0.5 - Math.asinh(Math.tan((lat * Math.PI) / 180)) / Math.PI / 2] as const;

/** How wide the map draws the whole world at `zoom`, in pixels: with its own drawing, or with pictures on a weak device. */
export const worldAt = (zoom: number) => 512 * 2 ** zoom;

/** The place there. */
export const fromWorld = ([right, down]: readonly [right: number, down: number]) =>
  [right * 360 - 180, (Math.atan(Math.sinh((0.5 - down) * 2 * Math.PI)) * 180) / Math.PI] as const;
