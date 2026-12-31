import { useFormatter } from "next-intl";
import notificationsWords from "@/lib/i18n/messages/notifications.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";

const useTranslations = translationsFrom(notificationsWords);

const HOUR = 3_600_000;
/** 1970년 1월 1일부터 센 서울의 날. 서울에는 여름 시간이 없어요. */
export const dayOf = (at: number) => Math.floor((at + 9 * HOUR) / (24 * HOUR));
/** 그 날이 든 주의 월요일. 0번째 날은 목요일이었어요. */
const mondayOf = (day: number) => day - ((day + 3) % 7);

/** 오늘 온 것, 이번 주(월요일부터)에 온 것, 그 앞의 것. */
export function groupOf(at: string, now: number): "today" | "week" | "before" {
  const [day, today] = [dayOf(Date.parse(at)), dayOf(now)];
  if (day >= today) return "today";
  return day >= mondayOf(today) ? "week" : "before";
}

/** 「12월 23일」, 다른 해의 것은 해까지. `weekday` 면 「12월 23일 수요일」. */
export function useDay(weekday = false): (at: string, now: number) => string {
  const format = useFormatter();
  return (at, now) => {
    const then = Date.parse(at);
    const day = {
      timeZone: "Asia/Seoul",
      month: "long",
      day: "numeric",
      ...(weekday && ({ weekday: "long" } as const)),
    } as const;
    const yearOf = (ms: number) => format.dateTime(ms, { timeZone: "Asia/Seoul", year: "numeric" });
    return format.dateTime(then, yearOf(then) === yearOf(now) ? day : { ...day, year: "numeric" });
  };
}

/** 오늘 온 것은 「10분 전」, 그 앞의 것은 「12월 23일」. */
export function useWhen(): (at: string, now: number) => string {
  const format = useFormatter();
  const t = useTranslations("notifications");
  const dayText = useDay();
  return (at, now) => {
    const then = Date.parse(at);
    // 폰의 시계가 조금 늦어도 「1분 뒤」라고 말하지 않아요.
    if (now - then < 60_000) return t("justNow");
    return groupOf(at, now) === "today" ? format.relativeTime(then, now) : dayText(at, now);
  };
}
