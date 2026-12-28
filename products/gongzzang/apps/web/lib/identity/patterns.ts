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
 * Pinned to version 5 on purpose. A complex carries two identifiers that are not computable from
 * each other: `catalog.industrial_complex.id`, minted with `Uuid::now_v7()`, and the lakehouse
 * `complex_id`, derived as a UUIDv5 in the Bronze-to-Silver job. The second one is what the
 * `complex` vector tile publishes as its feature id (`feature_id_property: "complex_id"`) and what
 * the panel opens on, so a v7 value arriving here means the two id spaces were mixed — which this
 * pattern turns into a rejected panel entry instead of a silent 404.
 *
 * The same invariant is enforced server-side by
 * `shared_kernel::lakehouse_complex_id::LakehouseComplexId` and, in the database, by the
 * `industrial_complex_lakehouse_complex_id_is_uuid_v5` and
 * `complex_boundary_publication_complex_id_is_uuid_v5` CHECK constraints.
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
