import { describe, expect, it } from "vitest";
import { type Regulation, regulationsInOrder } from "./regulations";

const line = (zone_code: string, inclusion: Regulation["inclusion"] = "포함") => ({
  zone_code,
  zone_name: zone_code,
  inclusion,
  remark: null,
});

describe("a parcel's regulations", () => {
  it("reads 포함, 저촉, 접함, and within each what decides a factory first", () => {
    const { first } = regulationsInOrder([
      line("UQS113", "접함"),
      line("UBC100"),
      line("ZZZ100", null),
      line("UDV100", "접함"),
      line("UQQ902"),
      line("UQS112", "저촉"),
      line("UHA210"),
      line("UBD100"),
    ]);
    expect(first.map((one) => one.zone_code)).toEqual([
      "UHA210",
      "UQQ902",
      "UBC100",
      "UBD100",
      "UQS112",
      "UDV100",
      "UQS113",
      "ZZZ100",
    ]);
  });

  it("folds the ninth on, and leaves none out", () => {
    const { first, more } = regulationsInOrder(
      Array.from({ length: 11 }, (_, at) => line(`UBC${at}`)),
    );
    expect(first).toHaveLength(8);
    expect(more.map((one) => one.zone_code)).toEqual(["UBC8", "UBC9", "UBC10"]);
  });
});
