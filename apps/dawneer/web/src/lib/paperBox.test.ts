import { describe, expect, it } from "vitest";

import { dragged } from "./paperBox";

describe("dragged", () => {
	it("is the same box whichever corner it was dragged from", () => {
		const box = { page: 2, left: 0.25, top: 0.5, width: 0.25, height: 0.25 };
		expect(dragged(2, { x: 0.25, y: 0.5 }, { x: 0.5, y: 0.75 })).toEqual(box);
		expect(dragged(2, { x: 0.5, y: 0.75 }, { x: 0.25, y: 0.5 })).toEqual(box);
	});

	it("stays on the page, and a click draws none", () => {
		expect(dragged(1, { x: 0.5, y: 0.5 }, { x: 1.4, y: -0.2 })).toEqual({
			page: 1,
			left: 0.5,
			top: 0,
			width: 0.5,
			height: 0.5,
		});
		expect(dragged(1, { x: 0.5, y: 0.5 }, { x: 0.5, y: 0.5 })).toBeNull();
	});
});
