import { describe, expect, it } from "vitest";

import { AIM, dragged, moved } from "./paperBox";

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

describe("moved", () => {
	it("moves by an arrow, resizes with Shift, and takes no other key", () => {
		expect(moved(AIM, "ArrowRight", false)?.left).toBeCloseTo(AIM.left + 0.01);
		expect(moved(AIM, "ArrowUp", true)?.height).toBeCloseTo(AIM.height - 0.005);
		expect(moved(AIM, "Tab", false)).toBeNull();
	});

	it("stays on the page", () => {
		let box = AIM;
		for (let n = 0; n < 300; n++) box = moved(box, "ArrowDown", false) ?? box;
		expect(box.top + box.height).toBeCloseTo(1);
		for (let n = 0; n < 300; n++) box = moved(box, "ArrowRight", true) ?? box;
		expect(box.left + box.width).toBeCloseTo(1);
	});
});
