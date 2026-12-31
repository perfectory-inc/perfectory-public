import findSaleWords from "@/lib/i18n/messages/find-sale.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import type { Sale, Wait } from "./sales";

const useTranslations = translationsFrom(findSaleWords);

/** What an auction or a public sale waits for, in words. */
export function useWaitWords(): (wait: Wait | null) => string {
  const t = useTranslations("find.sale.wait");
  return (wait) => {
    if (wait === null) return t("unknown");
    return wait.days === 0 ? t(`${wait.until}Today`) : t(wait.until, { days: wait.days });
  };
}

/** The day the list was received, and to check at its source before bidding. */
export function useReceivedWords(): (way: Sale["way"], receivedOn: string | undefined) => string {
  const t = useTranslations("find.sale.received");
  return (way, receivedOn) => {
    if (!receivedOn) return t("unknown");
    const [, month, day] = receivedOn.split("-").map(Number);
    return t(way, { month: month ?? 0, day: day ?? 0 });
  };
}
