import { expect, it } from "vitest";
import { parcel } from "@/tests/parcels";
import { ofSite } from "./site";

const building = { register_pk: "99999-1", floor_area_m2: 700, unit_count: 0 };
const standing = (site: object | null, buildings = [building]) =>
  parcel({ buildings: { buildings, site, unlinked_unit_count: 0 } });

it.each([
  ["what the register says of the site", standing({ floor_area_m2: 1250.5 }), 1250.5],
  ["left out where the register leaves it out", standing({ parking_count: 3 }), undefined],
  ["left out so of a lone building too", standing(null), undefined],
  ["none where nothing stands", standing(null, []), 0],
  ["none where the register has nothing of the land", parcel(), 0],
  ["not known while its register is not read", parcel({ buildings: "not_yet" }), undefined],
  ["not known where it is withheld", parcel({ buildings: "withheld" }), undefined],
  ["not known of no parcel", null, undefined],
])("the floor area of a parcel is %s", (_, land, said) => {
  expect(ofSite(land, "floor_area_m2")).toBe(said);
});
