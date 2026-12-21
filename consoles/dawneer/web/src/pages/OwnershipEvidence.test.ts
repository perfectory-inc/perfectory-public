import { describe, expect, it } from "vitest";

import { placeVerdict } from "./OwnershipEvidence";

const read = { state: "read" as const };

describe("a deed's place against the listing's", () => {
	it("says same, different, waiting or why not", () => {
		expect(placeVerdict({ ...read, place_id: "p1" }, "p1")).toBe(
			"매물 장소와 같음",
		);
		expect(placeVerdict({ ...read, place_id: "p1" }, "p2")).toBe(
			"매물 장소와 다름(등기부 p1)",
		);
		expect(placeVerdict({ ...read, place_id: "p1" }, null)).toContain(
			"매물 장소가 아직 없음",
		);
		expect(
			placeVerdict({ ...read, place_unresolved_reason: "no_match" }, "p1"),
		).toBe("장소로 놓지 못함: no_match");
		expect(placeVerdict(read, "p1")).toBe("장소로 놓는 중(몇 분)");
	});
});
