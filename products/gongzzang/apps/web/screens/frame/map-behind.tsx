/** @jsxImportSource @perfectory/ui */
"use client";

import { ListingMap } from "@/components/listings/listing-map";
import { PanelRenderer } from "@/components/panels/panel-renderer";

/** 판 뒤의 지도와, 그 지도에서 누른 것의 판. */
export default function MapBehind({
  naverMapsClientId,
}: {
  readonly naverMapsClientId: string;
}): React.ReactElement {
  return (
    <>
      <ListingMap naverMapsClientId={naverMapsClientId} />
      <PanelRenderer />
    </>
  );
}
