/** `YYYYMMDD` as `YYYY.MM.DD`; anything else as it came (the provider's text). */
export function dayLabel(day: string): string {
  return /^\d{8}$/.test(day) ? `${day.slice(0, 4)}.${day.slice(4, 6)}.${day.slice(6)}` : day;
}
