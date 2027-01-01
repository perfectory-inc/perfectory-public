"use client";

import { Read, useRead, useReads } from "@perfectory/ui/read";
import { useEffect } from "react";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import {
  type Building,
  type Parcel,
  parcelQuery,
  saidOf,
  standing,
  type Unit,
  unitsQuery,
} from "./parcel";

/** What a panel of a parcel opens with: the parcel, and what follows its name of a building or a sale. */
export interface OfParcel {
  readonly parcel: Parcel;
  readonly of?: string | undefined;
}

/**
 * The parcel an address names, null when there is none. Of one that ended, it is the parcel on its spot today, which
 * takes its name in the address.
 */
export function useParcel(name: string): Read<Parcel | null> {
  const { rename } = usePanelStack();
  const read = useRead(parcelQuery(name));
  const none = () => undefined;
  const today = read.match({
    waiting: none,
    lost: none,
    read: (found) => (found?.instead_of ? found.place_id : undefined),
  });
  useEffect(() => {
    if (today) rename(name, today);
  }, [name, today, rename]);
  return read.map(standing);
}

/** The buildings on a parcel and all of their units. */
export interface Register {
  readonly buildings: readonly Building[];
  readonly units: readonly Unit[];
}

/** Those of each parcel by its name. */
export function useRegisters(names: readonly string[]): Read<Register>[] {
  const parcels = useReads(names.map(parcelQuery));
  const units = useReads(names.map(unitsQuery));
  return parcels.map((read, at) =>
    read.flatMap((parcel) =>
      (units[at] ?? Read.waiting).map((here) => ({
        buildings: saidOf(parcel, "buildings")?.buildings ?? [],
        units: here,
      })),
    ),
  );
}
