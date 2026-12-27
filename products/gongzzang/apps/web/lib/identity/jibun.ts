/**
 * The lot number a PNU spells: its 11th digit is the 대장 구분 (2 is 임야대장, written 산), then
 * four digits of 본번 and four of 부번, a 부번 of 0 left out. The same rule as dawneer's
 * `consoles/dawneer/web/src/lib/labels.ts`.
 */
export function jibunOf(pnu: string, mountain: string): string {
  const main = Number(pnu.slice(11, 15));
  const sub = Number(pnu.slice(15, 19));
  const lot = sub === 0 ? `${main}` : `${main}-${sub}`;
  return pnu[10] === "2" ? `${mountain} ${lot}` : lot;
}
