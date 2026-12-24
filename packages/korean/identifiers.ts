/** 사업자번호: 123-45-67890. 열 자리가 아니면 받은 그대로. */
export function formatBusinessNo(businessNo: string): string {
  return businessNo.length === 10
    ? `${businessNo.slice(0, 3)}-${businessNo.slice(3, 5)}-${businessNo.slice(5)}`
    : businessNo;
}

/** 필지 번호(PNU)의 지번: 9999900000203000001 → "산 300-1". */
export function lotOfPnu(pnu: string): string {
  const main = Number(pnu.slice(11, 15));
  const sub = Number(pnu.slice(15, 19));
  return `${pnu[10] === "2" ? "산 " : ""}${main}${sub > 0 ? `-${sub}` : ""}`;
}

/** 필지 번호를 법정동 코드와 지번으로: "9999900000 산 300-1". 열아홉 자리가 아니면 받은 그대로. */
export function formatPnu(pnu: string): string {
  return /^\d{19}$/.test(pnu) ? `${pnu.slice(0, 10)} ${lotOfPnu(pnu)}` : pnu;
}
