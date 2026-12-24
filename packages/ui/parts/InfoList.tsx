import type { ReactNode } from "react";

export type InfoListProps = {
  /** 이름과 값. 줄 자리에 값이 없으면 그 줄은 없다. */
  rows: ([name: string, value: ReactNode] | false | "" | null | undefined)[];
};

/** 이름 왼쪽, 값 오른쪽으로 늘어놓는다. 값이 비면 「없음」. */
export function InfoList({ rows }: InfoListProps) {
  return (
    <dl className="info-list">
      {rows.map(
        (row) =>
          row && (
            <div key={row[0]} className="info-list__row">
              <dt className="info-list__name">{row[0]}</dt>
              <dd className="info-list__value">{row[1] || "없음"}</dd>
            </div>
          ),
      )}
    </dl>
  );
}
