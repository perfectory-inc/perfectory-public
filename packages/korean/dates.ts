const SEOUL = { timeZone: "Asia/Seoul" } as const;
const DAY = new Intl.DateTimeFormat("ko-KR", { ...SEOUL, dateStyle: "long" });
const TIME = new Intl.DateTimeFormat("ko-KR", {
  ...SEOUL,
  dateStyle: "medium",
  timeStyle: "short",
});
const CLOCK = new Intl.DateTimeFormat("ko-KR", { ...SEOUL, timeStyle: "short" });
const ISO_DAY = new Intl.DateTimeFormat("en-CA", SEOUL);
const ISO_CLOCK = new Intl.DateTimeFormat("en-GB", { ...SEOUL, timeStyle: "short" });

/** 날짜나 때를 서울의 날로: "2026년 12월 1일". */
export function formatDay(at: string | Date): string {
  return DAY.format(new Date(at));
}

/** 공공 자료가 글자로 적은 달, 날, 때: "2026.12", "2026.12.01", "2026.12.01 14:00". 다른 글은 온 그대로. */
export function formatSourceDay(said: string): string {
  return said
    .replace(/^(\d{4})-?(\d{2})$/, "$1.$2")
    .replace(/^(\d{4})-?(\d{2})-?(\d{2})$/, "$1.$2.$3")
    .replace(/^(\d{4})(\d{2})(\d{2})(\d{2})(\d{2})(\d{2})?$/, "$1.$2.$3 $4:$5");
}

/** 때를 서울의 날과 시각으로: "2026. 12. 1. 오후 3:20". */
export function formatTime(at: string | Date): string {
  return TIME.format(new Date(at));
}

/** 때를 서울의 시각만으로: "오후 3:20". */
export function formatClock(at: string | Date): string {
  return CLOCK.format(new Date(at));
}

/** 얼마나 지났는지, 다 찬 가장 큰 단위로: "방금", "5분 전", "3일 전". 이틀까지는 시간으로 센다. */
export function formatAgo(at: string | Date, now: Date = new Date()): string {
  const minutes = Math.floor((now.getTime() - new Date(at).getTime()) / 60_000);
  if (minutes < 1) return "방금";
  if (minutes < 60) return `${minutes}분 전`;
  const hours = Math.floor(minutes / 60);
  return hours < 48 ? `${hours}시간 전` : `${Math.floor(hours / 24)}일 전`;
}

/** 서울의 오늘, "2026-12-01". */
export function koreaToday(now: Date = new Date()): string {
  return ISO_DAY.format(now);
}

/** 때를 서울의 시각으로, 고르는 칸의 값: "15:20". */
export function koreaClock(at: string | Date): string {
  return ISO_CLOCK.format(new Date(at));
}
