/** A canonical PNU: the pattern of the foundation's pnu.contract.json (edge-contract.test.ts holds them equal). */
export const PNU_PATTERN = /^[0-9]{10}[1289][0-9]{8}$/;
/** The platform's listing id: a lowercase hyphenated UUIDv7, the panel's `listing:` entry. */
export const LISTING_ID_PATTERN =
  /^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/;
/** A listing being reported, and the reason once it is picked. */
export const REPORT_ID_PATTERN =
  /^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}(-[a-z_]+)?$/;
/**
 * The lakehouse identity of an industrial complex, as a lowercase hyphenated UUIDv5.
 *
 * Pinned to version 5: a complex's id is derived from its official code, and the `complex` vector tile
 * publishes it as its feature id. A value of another version is no complex's, so the panel refuses it
 * instead of asking for a document that cannot be there.
 */
export const LAKEHOUSE_COMPLEX_ID_PATTERN =
  /^[0-9a-f]{8}-[0-9a-f]{4}-5[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/;
const inner = ({ source }: RegExp) => source.slice(1, -1);
/** What an address calls a parcel: its place in the registry, made as a complex's id is, or a number it has or had. */
const PARCEL = `(?:${inner(LAKEHOUSE_COMPLEX_ID_PATTERN)}|${inner(PNU_PATTERN)})`;
export const PARCEL_NAME_PATTERN = new RegExp(`^${PARCEL}$`);
/** One building of a parcel, or `loose`: its units the register ties to no building. */
export const BUILDING_ID_PATTERN = new RegExp(
  `^${PARCEL}-([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}|loose)$`,
);
/** One thing the court or Onbid sells on a parcel: whose it is, and its number there. */
export const SALE_ID_PATTERN = new RegExp(`^${PARCEL}-(court|onbid)-[0-9A-Za-z가-힣-]+$`);
/** The parcel's name a panel's id begins with, and what follows it of a building or a sale. */
export const OF_PARCEL_PATTERN = new RegExp(`^(${PARCEL})(?:-(.+))?$`);
/** An 읍면동 in force: the first eight digits of its 법정동 code. */
export const TOWN_ID_PATTERN = /^[0-9]{8}$/;
