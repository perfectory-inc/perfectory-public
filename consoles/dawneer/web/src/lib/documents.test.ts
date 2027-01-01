import { describe, expect, it } from "vitest";

import {
	documentFilter,
	documentQuery,
	resultPill,
	shortId,
	whyUnread,
} from "./documents";

describe("why a document is not wholly read", () => {
	it("says the reason, or the names of the fields left unread", () => {
		expect(whyUnread({ reason: "no_answer", unread_fields: [] })).toBe(
			"한 시간 동안 답이 없음",
		);
		expect(
			whyUnread({ reason: null, unread_fields: ["owner", "address"] }),
		).toBe("못 읽은 칸: 소유자, 소재지");
		expect(whyUnread({ reason: null, unread_fields: [] })).toBe("");
	});
});

describe("a comparison's pill", () => {
	it("says same, different or unknown, and in time for an issue date", () => {
		const place = { with: "listing_place", id: null, why: null } as const;
		const issued = { with: "issued_within", id: null, why: null } as const;
		expect(resultPill({ ...place, result: "same" })).toEqual(["ok", "같음"]);
		expect(resultPill({ ...place, result: "different" })).toEqual([
			"bad",
			"다름",
		]);
		expect(resultPill({ ...place, result: "unknown" })).toEqual([
			"idle",
			"알 수 없음",
		]);
		expect(resultPill({ ...issued, result: "same" })).toEqual(["ok", "맞음"]);
		expect(resultPill({ ...issued, result: "different" })).toEqual([
			"bad",
			"지남",
		]);
	});
});

describe("the list's filter", () => {
	it("goes to the address and back, and drops what the API does not take", () => {
		const filter = { show: "all", kind: "title_deed", from: "2026-12-01" } as const;
		expect(documentFilter(documentQuery(filter))).toEqual(filter);
		expect(documentFilter("kind=&name=x&state=failed")).toEqual({
			state: "failed",
		});
		expect(documentQuery({})).toBe("");
	});
});

it("shortens an id to its two ends", () => {
	expect(shortId("01937c00-0000-7000-8000-00000000c0a1")).toBe("0193…c0a1");
});
