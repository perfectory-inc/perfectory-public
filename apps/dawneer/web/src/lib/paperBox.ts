/** A point on a page, as ratios of its width and height. */
export type Point = { x: number; y: number };

const ratio = (value: number) => Math.min(1, Math.max(0, value));

/** The box dragged from `a` to `b` on `page`, kept on the page; none for a click. */
export function dragged(page: number, a: Point, b: Point) {
	const [left, right] = [ratio(Math.min(a.x, b.x)), ratio(Math.max(a.x, b.x))];
	const [top, bottom] = [ratio(Math.min(a.y, b.y)), ratio(Math.max(a.y, b.y))];
	const [width, height] = [right - left, bottom - top];
	return width > 0.002 && height > 0.002
		? { page, left, top, width, height }
		: null;
}
