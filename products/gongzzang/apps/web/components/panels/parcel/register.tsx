// Side effect only: importing this file registers the parcel kind once.
import type { ComponentType } from "react";
import { FactWords } from "@/features/parcel/fact-words";
import { ParcelFloorsCard } from "@/features/parcel/facts/buildings/floors";
import { ParcelBuildingsCard } from "@/features/parcel/facts/buildings/units";
import { ParcelListingsCard } from "@/features/parcel/facts/listings/card";
import { fetchParcelListings } from "@/features/parcel/facts/listings/listings";
import { ParcelPanel } from "@/features/parcel/panel";
import { type BuildingsResponse, fetchBuildings } from "@/lib/api/buildings";
import { type FloorsResponse, fetchFloors } from "@/lib/api/floors";
import { fetchParcel, type ParcelDocument } from "@/lib/api/parcels";
import { PNU_PATTERN } from "@/lib/identity/patterns";
import type { ListingPage } from "@/lib/listings/platform";
import { defineKind, defineView } from "@/lib/panel/registry";

/** A view that can read the facts' own words. */
function worded<Props extends object>(View: ComponentType<Props>) {
  return function Worded(props: Props) {
    return (
      <FactWords>
        <View {...props} />
      </FactWords>
    );
  };
}

defineKind({
  kind: "parcel",
  idPattern: PNU_PATTERN,
  views: {
    summary: defineView<"parcel", ParcelDocument>({
      component: worded(ParcelPanel),
      fetcher: (id, signal) => fetchParcel(id, signal),
      staleTime: 5 * 60_000,
      links: [],
    }),
    buildings: defineView<"parcel", BuildingsResponse>({
      component: worded(ParcelBuildingsCard),
      fetcher: (id, signal) => fetchBuildings(id, signal),
      // The units' prices are one document per building, named by the building ids
      // this fetch returns, so the card asks them all at once when it arrives.
      staleTime: 5 * 60_000,
      links: [],
    }),
    floors: defineView<"parcel", FloorsResponse>({
      component: worded(ParcelFloorsCard),
      fetcher: (id, signal) => fetchFloors(id, signal),
      staleTime: 5 * 60_000,
      links: [],
    }),
    listings: defineView<"parcel", ListingPage>({
      component: worded(ParcelListingsCard),
      fetcher: (id, signal) => fetchParcelListings(id, signal),
      staleTime: 60_000,
      links: [],
    }),
  },
  // parcel data flows through V-World which is auth-gated upstream + the
  // /listings map (only entry point) is auth-gated, so true is the safe pick.
  // Spec § 6 example shows false; we diverge consciously here.
  authGate: { required: true },
  i18nNamespace: "panels.parcel",
});
