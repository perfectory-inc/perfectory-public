/** @jsxImportSource @perfectory/ui */
"use client";

import { useNarrow } from "@perfectory/ui";
import dynamic from "next/dynamic";
import { createContext, type ReactNode, useContext, useEffect, useState } from "react";
import { OpenBoard } from "../find/open-board";

const ListingMap = dynamic(
  () => import("@/components/listings/listing-map").then((loaded) => loaded.ListingMap),
  { ssr: false },
);

const MapKey = createContext("");
/** 지도 회사가 준 이 사이트의 이름표. 틀이 서버에서 읽어 줘요. */
export const MapKeyProvider = MapKey.Provider;

/** 지도 위의 판들. 휴대폰에서는 판이 화면을 덮으니 지도를 부르지 않아요. */
export function MapBoard({ children }: { readonly children?: ReactNode }): React.ReactElement {
  const mapKey = useContext(MapKey);
  const narrow = useNarrow();
  // 서버와 첫 그림에서는 휴대폰인지 몰라요.
  const [known, setKnown] = useState(false);
  useEffect(() => setKnown(true), []);
  return (
    <OpenBoard behind={known && !narrow && <ListingMap naverMapsClientId={mapKey} />}>
      {children}
    </OpenBoard>
  );
}
