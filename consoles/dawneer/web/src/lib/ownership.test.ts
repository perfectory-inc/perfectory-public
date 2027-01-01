import { describe, expect, it } from "vitest";

import type { StaffDocument } from "@perfectory/platform/member";
import { needsReason, ownersRead, papersOfAnother } from "./ownership";

const paper = (
	document_id: string,
	kind: StaffDocument["kind"],
	...fields: [string, string | null][]
) =>
	({
		document_id,
		kind,
		fields: fields.map(([field, text]) => ({ field, text })),
	}) as unknown as StaffDocument;

describe("who agreed to a direct listing", () => {
	const documents = [
		paper("deed-land", "title_deed", ["owner", "합성 일"], ["owner", "합성이"]),
		paper("deed-building", "title_deed", ["owner", "합성일"], ["owner", null]),
		paper("power", "power_of_attorney", ["principal", "합성이"]),
		paper("seal-1", "seal_certificate", ["name", "합성이"]),
		paper("seal-2", "seal_certificate"),
	];

	it("counts a name on two deeds once and twice on one deed twice", () => {
		expect(ownersRead(documents)).toEqual(["합성 일", "합성이"]);
		const twice = paper("deed-2", "title_deed", ["owner", "합성일"], ["owner", "합성일"]);
		expect(ownersRead([...documents, twice])).toHaveLength(3);
	});

	it("asks why when fewer are named than were read, or a deed was not read", () => {
		expect(needsReason(documents, 2)).toBe(false);
		expect(needsReason(documents, 1)).toBe(true);
		expect(needsReason([paper("deed-3", "title_deed")], 1)).toBe(true);
	});

	it("offers each 위임장 with each 인감증명서", () => {
		expect(papersOfAnother(documents)).toEqual([
			{
				agreed: { power_of_attorney: "power", seal_certificate: "seal-1" },
				label: "위임장 1 (합성이) + 인감증명서 1 (합성이)",
			},
			{
				agreed: { power_of_attorney: "power", seal_certificate: "seal-2" },
				label: "위임장 1 (합성이) + 인감증명서 2 (이름을 못 읽음)",
			},
		]);
		expect(papersOfAnother(documents.slice(0, 2))).toEqual([]);
	});
});
