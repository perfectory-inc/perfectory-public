/** @jsxImportSource @perfectory/ui */
"use client";

import { Panel } from "@perfectory/ui";
import { useQuery } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import { ListingSummaryCard } from "@/components/panels/listing/summary";
import { fetchListing, listingPanelKey } from "@/lib/listings/platform";
import { usePanelWay } from "@/lib/panel/use-panel-way";
import { WaitingPanel, waitOn } from "../frame/waiting-panel";
import { ShareButton } from "./share";

/** 매물 하나. 내용은 매물 서비스가 올라가면 새 그림으로 바꿔요. */
export default function ListingPanel({ id }: { readonly id: string }): React.ReactElement {
  const t = useTranslations("find.listing");
  const way = usePanelWay();
  const read = useQuery({
    queryKey: listingPanelKey(id),
    queryFn: ({ signal }) => fetchListing(id, signal),
    staleTime: 60_000,
  });
  if (!read.data) {
    return (
      <WaitingPanel
        title={t("title")}
        way={way}
        read={waitOn(read)}
        none={{ title: t("none"), what: t("noneWhat") }}
      />
    );
  }
  return (
    <Panel title={t("title")} actions={<ShareButton />} {...way}>
      <ListingSummaryCard entry={{ kind: "listing", id, view: "summary" }} data={read.data} />
    </Panel>
  );
}
