import { createTranslator } from "next-intl";
import { describe, expect, it } from "vitest";
import koMessages from "@/lib/i18n/ko.json";
import { unitFloorText } from "./unit-floor";

const t = createTranslator({
  locale: "ko",
  messages: koMessages,
  namespace: "panels.parcel.floors",
});
const floor = (floor_kind: string | null, floor_number: number | null) => ({
  floor_kind,
  floor_number,
});

describe("unit floor — composed from the data's values", () => {
  it("writes each floor kind from its number", () => {
    expect(unitFloorText(floor("basement", 2), t)).toBe("지하 2층");
    expect(unitFloorText(floor("above_ground", 12), t)).toBe("12층");
    expect(unitFloorText(floor("rooftop", null), t)).toBe("옥탑");
    expect(unitFloorText(floor("all_floors", null), t)).toBe("전층");
  });

  it("says nothing where the data does not place the floor", () => {
    expect(unitFloorText(floor("unknown", null), t)).toBeNull();
    expect(unitFloorText(floor("above_ground", null), t)).toBeNull();
    expect(unitFloorText(floor("a_kind_not_yet_known", 3), t)).toBeNull();
  });

  it("says the register's own word where it gives no kind", () => {
    expect(unitFloorText({ floor_kind: null, floor_label: "지하1층" }, t)).toBe("지하1층");
    expect(unitFloorText({ floor_kind: null, floor_label: " " }, t)).toBeNull();
  });
});
