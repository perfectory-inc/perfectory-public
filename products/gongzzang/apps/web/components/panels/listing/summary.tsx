"use client";
import { Badge, QueryState, ReadsFailed, Skeleton, WIDE_SCREEN } from "@gongzzang/ui";
import { useQuery } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import { BookmarkButton } from "@/components/bookmarks/bookmark-button";
import { ReportListingButton } from "@/components/listings/report-listing";
import { PhotoGrid, PhotoTile } from "@/components/media/photo-grid";
import { Facts } from "@/components/panels/facts";
import { BuildingUnsaid } from "@/components/panels/listing/building-unsaid";
import { useBuildingWords } from "@/components/panels/parcel/building-words";
import { parcelBuildingsQuery } from "@/components/panels/parcel/queries";
import { parcelAddress, parcelQuery } from "@/lib/api/parcels";
import { parcelMediaStore } from "@/lib/api/public-auction";
import { optionsOf } from "@/lib/listings/asset-fields";
import { formatAreaM2, formatAreaPyeong, formatPriceKrw } from "@/lib/listings/format";
import { type Lot, useListingLand } from "@/lib/listings/land";
import { useLandWords, useOfferedBadges, useOfferedParts } from "@/lib/listings/offered";
import { optionRows } from "@/lib/listings/options";
import {
  descriptionText,
  fetchShownPhotos,
  type Listing,
  lacksBuilding,
} from "@/lib/listings/platform";
import { useListingPrice } from "@/lib/listings/price";
import { isBuilding, isLand, isUnit, scopeOf } from "@/lib/listings/schema";
import { type StoredFile, storedPhoto } from "@/lib/media/photo-src";
import type { PanelStackEntry } from "@/lib/panel/types";
import { usePanelStack } from "@/lib/panel/use-panel-stack";

/** The cover fills the panel: the whole width of a phone, one 420px column beside a page. */
const COVER_SIZES = `${WIDE_SCREEN} 420px, 100vw`;

type Row = readonly [string, React.ReactNode];

/**
 * The platform's listing: its photos from the shared media store, kind, deal, price,
 * where it is (the parcel's address and area, the parcel panel's own read), its terms, each asset's options, the
 * description and tags.
 */
export function ListingSummaryCard({
  data,
}: {
  entry: Extract<PanelStackEntry, { kind: "listing" }>;
  data: Listing | null;
}) {
  const t = useTranslations("listings.detail");
  const tListings = useTranslations("listings");
  const tParcel = useTranslations("panels.parcel.summary");
  const tPanels = useTranslations("panels");
  const priceOf = useListingPrice();
  const landWords = useLandWords();
  const pnu = data?.primary_pnu ?? null;
  const parcel = useQuery({ ...parcelQuery(pnu ?? ""), enabled: pnu !== null });
  const landRows = useLandRows(data);
  // The panel renders "empty" for a null listing before it reaches here.
  if (!data) return null;
  const kind = data.category
    ? tListings(`values.Category.${data.category}`)
    : tListings(`values.AssetType.${data.asset_type}`);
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
  const assets = [...(data.assets ?? [])].sort((a, b) => a.order_number - b.order_number);
  const units = assets.filter(isUnit);

  return (
    <div className="flex flex-col gap-4 p-6">
      {data.visibility === "public" ? (
        <ListingPhotos keys={data.photos ?? []} alt={kind} />
      ) : (
        <SignedListingPhotos id={data.listing_id} alt={kind} />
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
                  <BuildingUnsaid
                    key="building"
                    pnus={[...new Set(assets.flatMap(({ pnu }) => pnu ?? []))]}
                  />,
                ],
              ]
            : terms
        }
      />
      {units.length > 1 && <OfferedUnits units={units} />}
      {assets
        .filter((asset) => units.length < 2 || !isUnit(asset))
        .map((asset, index) => (
          // biome-ignore lint/suspicious/noArrayIndexKey: an asset has no id of its own; its order is its identity.
          <AssetOptions key={index} asset={asset} />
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
function SignedListingPhotos({ id, alt }: { id: string; alt: string }) {
  const t = useTranslations("listings.detail");
  const photos = useQuery({
    queryKey: ["panel", "listing", "photos", id],
    queryFn: ({ signal }) => fetchShownPhotos(id, signal),
    staleTime: 5 * 60_000,
  });
  return (
    <QueryState
      read={photos}
      failed={t("photosFailed")}
      empty={null}
      loading={<Skeleton className="aspect-[4/3] w-full" />}
    >
      {({ photos: signed }) => (
        <div className="grid grid-cols-2 gap-2">
          {signed.map((photo) => (
            // biome-ignore lint/performance/noImgElement: a signed address, which the Next optimizer cannot fetch.
            <img
              key={photo.key}
              src={photo.url}
              alt={alt}
              className="aspect-[4/3] w-full rounded-md object-cover"
            />
          ))}
        </div>
      )}
    </QueryState>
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
  const pnu = data.primary_pnu;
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

type Asset = NonNullable<Listing["assets"]>[number];

/** Several units offered together: where they are, then what is said of those alike. */
function OfferedUnits({ units }: { units: readonly Asset[] }) {
  const t = useTranslations("listings");
  const partsOf = useOfferedParts(units);
  const rowsOf = useOptionRows();
  const said = (unit: Asset) => JSON.stringify(optionsOf(unit));
  const each = [...new Set(units.map(said))];
  return (
    <section className="flex flex-col gap-2 border-t border-hairline pt-4">
      <h3 className="text-body-md font-semibold text-ink">
        {t("offered.units", { count: units.length })}
      </h3>
      <ul className="text-body-sm text-muted">
        {partsOf(units).map(({ assets, name, facts }) => (
          <li key={assets[0]?.unit_id}>
            <Facts of={[name, ...facts]} />
          </li>
        ))}
      </ul>
      {each.map((options) => {
        const those = units.filter((unit) => said(unit) === options);
        const rows = those[0] ? rowsOf(those[0]) : [];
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

/** The options written of an asset, each with its words. */
function useOptionRows(): (asset: Asset) => Row[] {
  const t = useTranslations("listings");
  const label = (key: string) => (t.has(key) ? t(key) : null);
  return (asset) =>
    [asset.building_options, asset.land_options, asset.unit_options].flatMap((options) =>
      optionRows(options as Record<string, unknown> | null, label, t("detail.yes")),
    );
}

/** One asset's filled options, headed by its kind and facility; a building also by what the register says it is. */
function AssetOptions({ asset }: { asset: Asset }) {
  const t = useTranslations("listings");
  const rows = useOptionRows()(asset);
  const key = asset.asset_type === "building" ? asset.building_register_key : null;
  const words = useBuildingWords();
  const register = useQuery({
    ...parcelBuildingsQuery(asset.pnu ?? ""),
    enabled: Boolean(key && asset.pnu),
  });
  const building = register.data?.buildings.find(({ register_pk }) => register_pk === key);
  // A unit's own number, floor and area, or those of the part of the building.
  const [part] = useOfferedParts([asset])([asset]);
  const facts = [
    // The register's floors and area are the whole building's: beside a part they would read as what is offered.
    ...(building ? [words(building).name, ...(asset.part ? [] : words(building).facts)] : []),
    ...(part && (asset.unit_id || asset.part) ? [part.name, ...part.facts] : []),
    ...(asset.part && asset.part.area_m2 === undefined ? [t("offered.areaUnsaid")] : []),
  ];
  if (rows.length === 0 && facts.length === 0) return null;
  const kind = t(`values.AssetType.${asset.asset_type}`);
  return (
    <section className="flex flex-col gap-2 border-t border-hairline pt-4">
      <h3 className="text-body-md font-semibold text-ink">
        {asset.facility_type
          ? `${kind} · ${t(`values.FacilityType.${asset.facility_type}`)}`
          : kind}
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
  const scope = scopeOf(data);
  const offered =
    scope === "all" ||
    (!scope && data.assets.some((asset) => isLand(asset) || (isBuilding(asset) && !asset.part)));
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
  if (data.occupancy_status) {
    rows.push([t("occupancyStatus"), tListings(`values.OccupancyStatus.${data.occupancy_status}`)]);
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
        // biome-ignore lint/suspicious/noArrayIndexKey: one asset's building and unit options may share a name.
        <div key={`${name}-${index}`} className="contents">
          <dt className="text-muted">{name}</dt>
          <dd>{value}</dd>
        </div>
      ))}
    </dl>
  );
}
