/** @jsxImportSource @perfectory/ui */
"use client";

import { useRead } from "@perfectory/ui/read";
import dynamic from "next/dynamic";
import { useSearchParams } from "next/navigation";
import { useTranslations } from "next-intl";
import { STEPS } from "@/lib/listings/answers";
import { type MyListing, newestListingQuery } from "@/lib/listings/mutations";
import { ROUTES } from "@/lib/routes";
import { ComingPanel, ReadPanel } from "../frame/read-panel";
import { useWayOut } from "../me/way-out";

const useWay = () => useWayOut(undefined, ROUTES.me.listings);

/** 판의 코드를 받는 동안에도 판은 제자리에 서 있어요. */
const Opening = () => (
  <ComingPanel title={useTranslations("sell.manage")("title")} way={useWay()} />
);

// 매물을 읽는 동안에는 목록만 있으면 돼요.
const Manage = dynamic(() => import("./manage").then((loaded) => loaded.Manage), {
  loading: Opening,
});
const EditStep = dynamic(() => import("./edit-step").then((loaded) => loaded.EditStep), {
  loading: Opening,
});
const HandOver = dynamic(() => import("./hand-over").then((loaded) => loaded.HandOver), {
  loading: Opening,
});
const Papers = dynamic(() => import("./papers").then((loaded) => loaded.Papers), {
  loading: Opening,
});

/**
 * 내 매물 하나(`/me/listings/<번호>`): 가장 새 판. `?edit=` 는 물음 하나를 고치고, `?papers` 는 소유 확인 서류,
 * `?hand-over` 는 맡을 사람이에요.
 */
export function HeldListing({ id }: { readonly id: string }): React.ReactElement {
  const t = useTranslations("sell.manage");
  return (
    <ReadPanel
      title={t("title")}
      way={useWay()}
      read={useRead(newestListingQuery(id))}
      none={{ title: t("gone"), what: t("goneWhat") }}
    >
      {(held) => <Newest held={held} />}
    </ReadPanel>
  );
}

function Newest({ held }: { readonly held: MyListing }) {
  const asked = useSearchParams();
  const step = STEPS.find((each) => each !== "check" && each === asked.get("edit"));
  // 저장하면 새 판이 되고, 그 판에서 다시 시작해요.
  if (!held.state.can_edit) return <Manage held={held} />;
  if (step) return <EditStep key={`${held.listing.version}:${step}`} held={held} first={step} />;
  if (asked.has("papers")) return <Papers held={held} />;
  if (asked.has("hand-over")) return <HandOver held={held} />;
  return <Manage key={held.listing.version} held={held} />;
}
