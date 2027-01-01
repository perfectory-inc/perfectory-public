// @vitest-environment happy-dom
import type { Complex, ComplexList } from "@perfectory/platform/data";
import { screen } from "@testing-library/react";
import { expect, it, vi } from "vitest";

import { type Asked, id, refused, serves, shows } from "../testing/serves";
import { ComplexesPage } from "./ComplexesPage";

const complexes = Array.from({ length: 51 }, (_, at) => ({
  complex_id: id(at),
  official_complex_code: String(999000 + at),
  name: `합성단지 ${String(at).padStart(2, "0")}`,
  kind_raw: "국가",
  status_raw: "준비중",
  sido_code: "99",
  sido_name: "합성시",
  official_area_sqm: "3305.50",
  part_complex_ids: [],
}));

const show = (complexId: string | null) => {
  const list = vi.fn(() => ({ complexes }) satisfies ComplexList);
  const one = vi.fn(({ path }: Asked): Complex => {
    const line = complexes.find(({ complex_id }) => complex_id === path?.complex_id);
    if (!line) throw refused(404);
    return { ...line, lot_sales_status_raw: "분양중" };
  });
  serves({ complexes: list, complex: one });
  shows(<ComplexesPage complexId={complexId} />);
  return { list, one };
};

it("shows more of a list it read once", async () => {
  const { list, one } = show(null);
  expect(await screen.findByRole("link", { name: "합성단지 00" })).toBeTruthy();
  expect(screen.getByText(/51개 가운데 50개/)).toBeTruthy();
  screen.getByRole("button", { name: "더 보기" }).click();
  expect(await screen.findByRole("link", { name: "합성단지 50" })).toBeTruthy();
  expect(screen.queryByRole("button", { name: "더 보기" })).toBeNull();
  expect(list).toHaveBeenCalledTimes(1);
  expect(one).not.toHaveBeenCalled();
});

it("opens one by its id", async () => {
  const { one } = show(id(7));
  expect(await screen.findByText("분양중")).toBeTruthy();
  expect(screen.getByRole("heading", { name: "합성단지 07" })).toBeTruthy();
  expect(one).toHaveBeenCalledExactlyOnceWith({ path: { complex_id: id(7) } });
});

it("says so when no complex has the address's id, and still lists the others", async () => {
  show("nowhere");
  expect(await screen.findByText("없는 산업단지입니다.")).toBeTruthy();
  expect(await screen.findByRole("link", { name: "합성단지 00" })).toBeTruthy();
});
