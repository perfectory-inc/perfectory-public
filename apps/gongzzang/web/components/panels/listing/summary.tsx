"use client";
import { Badge, ReadsFailed, WIDE_SCREEN } from "@gongzzang/ui";
import { useQuery } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import { BookmarkButton } from "@/components/bookmarks/bookmark-button";
import { PlaceName } from "@/components/listings/facilities-fold";
import { ReportListingButton } from "@/components/listings/report-listing";
import { PhotoGrid, PhotoTile } from "@/components/media/photo-grid";
import { Facts } from "@/components/panels/facts";
import { BuildingUnsaid } from "@/components/panels/listing/building-unsaid";
import { parcelBuildingsQuery, useBuildingWords } from "@/features/parcel";
import { parcelAddress, parcelQuery } from "@/lib/api/parcels";
import { facilitiesOf, type Options } from "@/lib/listings/facilities";
import { formatAreaM2, formatAreaPyeong, formatPriceKrw } from "@/lib/listings/format";
import { type Lot, useListingLand } from "@/lib/listings/land";
import { useLandWords, useOfferedBadges, useOfferedParts } from "@/lib/listings/offered";
import { optionRows } from "@/lib/listings/options";
import {
  descriptionText,
  kindOf,
  type Listing,
  type ListingView,
  lacksBuilding,
} from "@/lib/listings/platform";
import { useListingPrice } from "@/lib/listings/price";
import { isPart, isUnit, type Space } from "@/lib/listings/schema";
import { parcelMediaStore } from "@/lib/media/parcel-media";
import { type StoredFile, storedPhoto } from "@/lib/media/photo-src";
import type { PanelStackEntry } from "@/lib/panel/types";
import { usePanelStack } from "@/lib/panel/use-panel-stack";

/** The cover fills the panel: the whole width of a phone, one 420px column beside a page. */
const COVER_SIZES = `${WIDE_SCREEN} 420px, 100vw`;

type Row = readonly [string, React.ReactNode];

/**
 * The platform's listing: its photos from the shared media store, kind, deal, price,
 * where it is (the parcel's address and area, the parcel panel's own read), its terms, what each building, unit and
 * parcel offered has, the description and tags.
 */
export function ListingSummaryCard({
  data: view,
}: {
  entry: Extract<PanelStackEntry, { kind: "listing" }>;
  data: ListingView | null;
}) {
  const data = view?.listing ?? null;
  const t = useTranslations("listings.detail");
  const tListings = useTranslations("listings");
  const tParcel = useTranslations("panels.parcel.summary");
  const tPanels = useTranslations("panels");
  const priceOf = useListingPrice();
  const landWords = useLandWords();
  const pnu = data?.parcels[0]?.pnu ?? null;
  const parcel = useQuery({ ...parcelQuery(pnu ?? ""), enabled: pnu !== null });
  const landRows = useLandRows(data);
  // The panel renders "empty" for a null listing before it reaches here.
  if (!data) return null;
  const kind = tListings(`values.${kindOf(data)}`);
  const price = priceOf(data);
  const tags = data.tags ?? [];
  const address = pnu
    ? parcelAddress(pnu, parcel.data?.legal_dong?.name, tParcel("mountain"))
    : null;
  const terms = listingTerms(
    data,
    price,
    landWords(data),
    landRows.rows,
    (key, values) => t(key, values),
    (key) => tListings(key),
  );
  const { parcels, spaces } = data;
  const units = spaces.filter(isUnit);

  return (
    <div className="flex flex-col gap-4 p-6">
      {view?.photos ? (
        <SignedListingPhotos photos={view.photos.items} alt={kind} />
      ) : (
        <ListingPhotos keys={data.photos ?? []} alt={kind} />
      )}
      <ListingHeader data={data} kind={kind} price={price} address={address} />
      <ReadsFailed what={tPanels("parcel.errors.loadFailed")} reads={landRows.reads} />
      <Rows
        rows={
          lacksBuilding(data)
            ? [
                ...terms,
                [
                  tListings("filter.has_building"),
                  <BuildingUnsaid key="building" pnus={parcels.map((parcel) => parcel.pnu)} />,
                ],
              ]
            : terms
        }
      />
      {units.length > 1 && <OfferedUnits units={units} />}
      {spaces
        .filter((space) => units.length < 2 || !isUnit(space))
        .map((space) => (
          <OfferedSpace key={space.space_id} space={space} />
        ))}
      {parcels.map(({ pnu: at, place_id: _place, place_unresolved_reason: _reason, ...has }) => (
        <ParcelUtilities key={at} pnu={parcels.length > 1 ? at : null} options={has} />
      ))}
      <p className="whitespace-pre-wrap border-t border-hairline pt-4 text-body-sm text-muted">
        {descriptionText(data.description)}
      </p>
      {tags.length > 0 && (
        <div className="flex flex-wrap gap-1 text-caption text-muted">
          {tags.map((tag) => (
            <span key={tag}>#{tag.replace(/^#+/, "")}</span>
          ))}
        </div>
      )}
    </div>
  );
}

/** The listing's photos in its order, from the shared media store: the first as the cover, the rest a grid. */
function ListingPhotos({ keys, alt }: { keys: readonly string[]; alt: string }) {
  const t = useTranslations("listings");
  const [cover, ...rest] = keys
    .map(storedPhoto)
    .filter((photo): photo is StoredFile => photo !== null);
  return (
    <>
      {cover && (
        <div className="relative aspect-[4/3] w-full overflow-hidden rounded-md bg-surface-cream-strong">
          <PhotoTile
            store={parcelMediaStore()}
            photo={cover}
            alt={alt}
            viewOriginal={t("card.viewOriginal")}
            sizes={COVER_SIZES}
          />
        </div>
      )}
      {rest.length > 0 && (
        <PhotoGrid
          store={parcelMediaStore()}
          photos={rest}
          altFallback={alt}
          viewOriginal={t("card.viewOriginal")}
        />
      )}
    </>
  );
}

/**
 * The photos of a listing not everyone sees: the edge serves only the public listings' photos, so the platform signs
 * a short-lived GET of each for the member who sees this one.
 */
function SignedListingPhotos({
  photos,
  alt,
}: {
  photos: NonNullable<ListingView["photos"]>["items"];
  alt: string;
}) {
  return (
    <div className="grid grid-cols-2 gap-2">
      {photos.map((photo) => (
        // biome-ignore lint/performance/noImgElement: a signed address, which the Next optimizer cannot fetch.
        <img
          key={photo.key}
          src={photo.url}
          alt={alt}
          className="aspect-[4/3] w-full rounded-md object-cover"
        />
      ))}
    </div>
  );
}

/** The kind, deal and terms as badges, the price, and where it is: the parcel's address, which opens the parcel. */
function ListingHeader({
  data,
  kind,
  price,
  address,
}: {
  data: Listing;
  kind: string;
  price: string;
  address: string | null;
}) {
  const t = useTranslations("listings.detail");
  const tListings = useTranslations("listings");
  const offered = useOfferedBadges(data);
  const { push } = usePanelStack();
  const pnu = data.parcels[0]?.pnu;
  return (
    <header className="flex flex-col gap-2">
      <div className="flex flex-wrap items-center gap-2">
        <Badge>{kind}</Badge>
        <Badge variant="outline">{tListings(`values.DealType.${data.deal_type}`)}</Badge>
        {offered.map((badge) => (
          <Badge key={badge} variant="outline">
            {badge}
          </Badge>
        ))}
        {data.price_negotiable && <Badge variant="outline">{tListings("card.negotiable")}</Badge>}
        <div className="ml-auto flex items-center">
          <BookmarkButton listingId={data.listing_id} />
          <ReportListingButton listingId={data.listing_id} />
        </div>
      </div>
      <div className="text-title-lg font-semibold text-ink">{price}</div>
      {pnu && address && (
        <button
          type="button"
          className="self-start text-left text-body-sm pointer-coarse:min-h-11 text-muted underline-offset-2 hover:underline"
          onClick={() => push({ kind: "parcel", id: pnu, view: "summary" })}
          title={t("openParcel")}
        >
          {address}
        </button>
      )}
    </header>
  );
}

/** Several units offered together: where they are, then what is said of those alike. */
function OfferedUnits({ units }: { units: readonly Space[] }) {
  const t = useTranslations("listings");
  const partsOf = useOfferedParts(units);
  const rowsOf = useOptionRows();
  const said = (unit: Space) => JSON.stringify(facilitiesOf(unit));
  const each = [...new Set(units.map(said))];
  return (
    <section className="flex flex-col gap-2 border-t border-hairline pt-4">
      <h3 className="text-body-md font-semibold text-ink">
        {t("offered.units", { count: units.length })}
      </h3>
      <ul className="text-body-sm text-muted">
        {partsOf(units).map(({ spaces, name, facts }) => (
          <li key={spaces[0]?.unit_id}>
            <Facts of={[name, ...facts]} />
          </li>
        ))}
      </ul>
      {each.map((options) => {
        const those = units.filter((unit) => said(unit) === options);
        const rows = those[0] ? rowsOf(facilitiesOf(those[0])) : [];
        if (rows.length === 0) return null;
        return (
          <div key={options} className="flex flex-col gap-2">
            {each.length > 1 && (
              <h4 className="text-body-sm font-medium text-ink">
                {partsOf(those)
                  .map(({ name }) => name)
                  .join(", ")}
              </h4>
            )}
            <Rows rows={rows} />
          </div>
        );
      })}
    </section>
  );
}

/** What is written of a building, a unit or a parcel, each with its words. */
function useOptionRows(): (options: Options) => Row[] {
  const t = useTranslations("listings");
  const label = (key: string) => (t.has(key) ? t(key) : null);
  return (options) => optionRows(options, label, t("detail.yes"));
}

/** What one building or unit has, headed by its kind and facility; a building also by what the register says it is. */
function OfferedSpace({ space }: { space: Space }) {
  const t = useTranslations("listings");
  const rows = useOptionRows()(facilitiesOf(space));
  const { pnu, building_register_key: key, facility_type } = space;
  const words = useBuildingWords();
  const register = useQuery({ ...parcelBuildingsQuery(pnu), enabled: key !== undefined });
  const building = register.data?.buildings.find(({ register_pk }) => register_pk === key);
  // A unit's own number, floor and area, or those of the part of the building.
  const [said] = useOfferedParts([space])([space]);
  const part = isPart(space);
  const facts = [
    // The register's floors and area are the whole building's: beside a part they would read as what is offered.
    ...(building ? [words(building).name, ...(part ? [] : words(building).facts)] : []),
    ...(said ? [said.name, ...said.facts] : []),
    ...(part && space.area_m2 === undefined ? [t("offered.areaUnsaid")] : []),
  ];
  if (rows.length === 0 && facts.length === 0) return null;
  const kind = t(`values.AssetType.${isUnit(space) ? "unit" : "building"}`);
  return (
    <section className="flex flex-col gap-2 border-t border-hairline pt-4">
      <h3 className="text-body-md font-semibold text-ink">
        {facility_type ? `${kind} · ${t(`values.FacilityType.${facility_type}`)}` : kind}
      </h3>
      {facts.length > 0 && (
        <p className="text-body-sm text-muted">
          <Facts of={facts} />
        </p>
      )}
      <Rows rows={rows} />
    </section>
  );
}

/** The electricity, gas and water of a parcel, by its address where the listing has more than one. */
function ParcelUtilities({ pnu, options }: { pnu: string | null; options: Options }) {
  const t = useTranslations("listings.values.AssetType");
  const rows = useOptionRows()(options);
  if (rows.length === 0) return null;
  return (
    <section className="flex flex-col gap-2 border-t border-hairline pt-4">
      <h3 className="text-body-md font-semibold text-ink">{t("land")}</h3>
      {pnu && <PlaceName pnu={pnu} />}
      <Rows rows={rows} />
    </section>
  );
}

/**
 * The land under the listing, its buildings' other parcels too. Of a listing that offers no land, or a part, it is the
 * land the building stands on, not what is offered.
 */
function useLandRows(
  data: Listing | null,
): Pick<ReturnType<typeof useListingLand>, "reads"> & { rows: Row[] } {
  const t = useTranslations("listings.detail");
  const { land, parcels, reads, unread } = useListingLand(data);
  if (!data || land?.named_m2 == null) return { reads, rows: [] };
  const { scope, spaces } = data;
  const offered =
    scope === "all" ||
    (!scope && (spaces.length === 0 || spaces.some((space) => !isUnit(space) && !isPart(space))));
  const words = (m2: number) => `${formatAreaM2(m2)} · ${formatAreaPyeong(m2)}`;
  const others = land.others.length;
  const count = parcels + others;
  const area =
    unread || land.total_m2 === null
      ? t("areaAlone", { area: words(land.named_m2) })
      : count > 1
        ? t("areaOf", { area: words(land.total_m2), count })
        : words(land.total_m2);
  const value = [area, others > 0 && land.total_m2 === null && t("areaOthers", { count: others })];
  const rows: Row[] = [[t(offered ? "area" : "areaUnder"), value.filter(Boolean).join(" · ")]];
  if (land.kept.length > 0) rows.push([t("areaKept"), <KeptLots key="kept" lots={land.kept} />]);
  return { reads, rows };
}

/** The parcels under the buildings that are not offered, each by its address and area. */
function KeptLots({ lots }: { lots: readonly Lot[] }) {
  return (
    <ul>
      {lots.map((lot) => (
        <KeptLot key={lot.pnu} lot={lot} />
      ))}
    </ul>
  );
}

function KeptLot({ lot: { pnu, area_m2 } }: { lot: Lot }) {
  const mountain = useTranslations("panels.parcel.summary")("mountain");
  const dong = useQuery(parcelQuery(pnu)).data?.legal_dong;
  return (
    <li>
      <Facts
        of={[
          parcelAddress(pnu, dong?.name, mountain),
          ...(area_m2 ? [`${formatAreaM2(area_m2)} · ${formatAreaPyeong(area_m2)}`] : []),
        ]}
      />
    </li>
  );
}

type Translate = (key: string, values?: Record<string, string>) => string;

/** The listing's terms: price, whether the land goes too, fee, the land's area, how it is dealt, who uses it now, move-in, when it was posted. */
function listingTerms(
  data: Listing,
  price: string,
  offered: string | null,
  land: readonly Row[],
  t: Translate,
  tListings: Translate,
): Row[] {
  const rows: Row[] = [[t("price"), price]];
  if (offered) rows.push([t("offered"), offered]);
  if (data.management_fee_krw) {
    rows.push([t("managementFee"), formatPriceKrw(data.management_fee_krw)]);
  }
  rows.push(...land);
  if (data.transaction_method) {
    rows.push([
      t("transactionMethod"),
      tListings(`values.TransactionMethod.${data.transaction_method}`),
    ]);
  }
  if (data.occupancy) {
    rows.push([t("occupancy"), tListings(`values.OccupancyKind.${data.occupancy.kind}`)]);
  }
  if (data.move_in_type) {
    const moveIn =
      data.move_in_type === "date_specified" && data.available_from
        ? data.available_from.slice(0, 10)
        : tListings(`values.MoveInType.${data.move_in_type}`);
    rows.push([t("moveIn"), data.move_in_negotiable ? t("moveInNegotiable", { moveIn }) : moveIn]);
  }
  if (data.published_at) rows.push([t("publishedAt"), data.published_at.slice(0, 10)]);
  rows.push([t("updatedAt"), data.updated_at.slice(0, 10)]);
  return rows;
}

function Rows({ rows }: { rows: readonly Row[] }) {
  return (
    <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-2 text-body-sm">
      {rows.map(([name, value], index) => (
        // biome-ignore lint/suspicious/noArrayIndexKey: two rows may share a name.
        <div key={`${name}-${index}`} className="contents">
          <dt className="text-muted">{name}</dt>
          <dd>{value}</dd>
        </div>
      ))}
    </dl>
  );
}
