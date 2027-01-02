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

/** Where the box that the keyboard moves starts: about as big as the six digits. */
export const AIM = { left: 0.4, top: 0.4, width: 0.12, height: 0.02 };

const STEPS: Record<string, [number, number]> = {
	ArrowLeft: [-0.01, 0],
	ArrowRight: [0.01, 0],
	ArrowUp: [0, -0.005],
	ArrowDown: [0, 0.005],
};

const between = (least: number, value: number, most: number) =>
	Math.min(most, Math.max(least, value));

/** `box` one step on, or one step bigger or smaller, kept on the page; none when `key` is no arrow. */
export function moved(
	box: typeof AIM,
	key: string,
	resizes: boolean,
): typeof AIM | null {
	const step = STEPS[key];
	if (!step) return null;
	const [x, y] = step;
	return resizes
		? {
				...box,
				width: between(0.01, box.width + x, 1 - box.left),
				height: between(0.005, box.height + y, 1 - box.top),
			}
		: {
				...box,
				left: between(0, box.left + x, 1 - box.width),
				top: between(0, box.top + y, 1 - box.height),
			};
}
