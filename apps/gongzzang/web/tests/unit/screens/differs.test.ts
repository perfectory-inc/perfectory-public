import type { CertificateReading } from "@perfectory/platform/member";
import { expect, it } from "vitest";
import { valuesOf } from "@/lib/data/business";
import { comparedToPaper } from "@/screens/business/differs";

const READING: CertificateReading = {
  registration_number: "9999900001",
  trade_name: "합성 상회",
  representatives: ["합성대표", "합성이사"],
  representatives_missing: false,
  opened_on: "2020-01-02",
  address: "예시로 99",
  sectors: [],
  items: [],
  corporate_registration_number: null,
  unsure: [],
};
const THREE = ["registration_number", "representative_name", "opened_on"] as const;
const values = { ...valuesOf(READING), representative_name: "합성 이사" };

it("등록증과 다르게 적은 칸만 짚어요. 띄어쓰기와 줄표는 다른 것이 아니에요", () => {
  expect(comparedToPaper(THREE, values, READING).how).toBe("same");
  expect(comparedToPaper(THREE, { ...values, opened_on: "2020-02-01" }, READING)).toEqual({
    how: "differs",
    fields: ["opened_on"],
  });
  expect(
    comparedToPaper([...THREE, "address"], { ...values, representative_name: "남" }, READING),
  ).toEqual({ how: "differs", fields: ["representative_name", "address"] });
});

it("읽지 못한 칸이 있으면 어느 칸인지 안다고 하지 않아요", () => {
  const unsure = { ...READING, unsure: ["opened_on" as const] };
  for (const reading of [null, unsure, { ...READING, representatives_missing: true }]) {
    const { how, fields } = comparedToPaper(THREE, values, reading);
    expect([how, fields.length]).toEqual(["unsure", 3]);
  }
});

it("셋이 맞으면 국세청이 말한 그 칸이에요", () => {
  expect(comparedToPaper(["trade_name"], values, null)).toEqual({
    how: "record",
    fields: ["trade_name"],
  });
});
