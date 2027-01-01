import { useExtra, useRead } from "@perfectory/ui/read";
import { useTranslations } from "next-intl";
import { asOf, editionQuery, type Parcel } from "@/lib/parcels/parcel";
import type { Sale, Wait } from "./sales";

/** What an auction or a public sale waits for, in words. */
export function useWaitWords(): (wait: Wait | null) => string {
  const t = useTranslations("find.sale.wait");
  return (wait) => {
    if (wait === null) return t("unknown");
    return wait.days === 0 ? t(`${wait.until}Today`) : t(wait.until, { days: wait.days });
  };
}

const LISTS = { court: "court_auction", onbid: "public_auction" } as const;

/** The day the list was received, and to check at its source before bidding; nothing while that day is not read: the panel names what it failed to read. */
export function useReceivedWords(parcel: Parcel): (way: Sale["way"]) => string {
  const t = useTranslations("find.sale.received");
  const read = useRead(editionQuery);
  useExtra(read, useTranslations("frame.lost")("edition"));
  return (way) =>
    read.match({
      waiting: () => "",
      lost: () => "",
      read: (edition) => {
        const day = asOf(edition, parcel, LISTS[way]);
        if (!day) return t("unknown");
        const [, month = 0, date = 0] = day.split("-").map(Number);
        return t(way, { month, day: date });
      },
    });
}
