import { describe, expect, it } from "vitest";

import { PlatformError } from "@perfectory/platform";
import {
	ending,
	organizationNumbers,
	registrationNumber,
	staffRefusal,
} from "./claims";

describe("how an approval may end the earlier representatives", () => {
	it("asks for a reason unless the tax office denied every one", () => {
		const said = (...all: ("yes" | "no" | "no_answer" | "cannot_ask")[]) =>
			ending(all.map((still_represents) => ({ still_represents })));
		expect(said()).toBe("none");
		expect(said("no", "no")).toBe("denied");
		for (const other of ["yes", "no_answer", "cannot_ask"] as const)
			expect(said("no", other)).toBe("needs_reason");
	});
});

it("writes a business's number in its three parts and an office's as it came", () => {
	expect(registrationNumber("business", "9999900001")).toBe("999-99-00001");
	expect(registrationNumber("brokerage", "99999-2099-00001")).toBe(
		"99999-2099-00001",
	);
});

it("names a business by each workplace's number and an office by its own", () => {
	const at = (registration_number: string) => ({
		registration_number,
		trade_name: null,
		standing: "open" as const,
	});
	expect(
		organizationNumbers({
			registration_number: null,
			workplaces: [at("9998100001"), at("9998500001")],
		}),
	).toBe("999-81-00001, 999-85-00001");
	expect(
		organizationNumbers({
			registration_number: "99999-2099-00001",
			workplaces: [],
		}),
	).toBe("99999-2099-00001");
});

it("names the role a refusal is about, and otherwise says the service's words", () => {
	expect(staffRefusal(new PlatformError(403, undefined, undefined))).toContain("권한");
	expect(staffRefusal(new PlatformError(409, undefined, { detail: "그 사이 바뀌었습니다." }))).toBe(
		"그 사이 바뀌었습니다.",
	);
});
