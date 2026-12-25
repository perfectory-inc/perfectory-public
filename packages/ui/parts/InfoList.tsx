import type { ReactNode } from "react";
import { cls } from "../cls";

export type InfoListProps = {
  /** 이름과 값. 줄 자리에 값이 없으면 그 줄은 없다. */
  rows: ([name: string, value: ReactNode] | false | "" | null | undefined)[];
  /**
   * `lines` 는 값이 오른쪽 끝에 있고 줄마다 선이 있다: 좁은 판의 자료.
   * `cells` 는 한 줄에 셋씩, 이름 아래에 값이 있다: 맨 위에서 한눈에 볼 것.
   */
  look?: "lines" | "cells";
};

/** 이름 왼쪽, 값 오른쪽으로 늘어놓는다. 값이 비면 「없음」. */
export function InfoList({ rows, look }: InfoListProps) {
  return (
    <dl className={cls("info-list", { look })}>
      {rows.map(
        (row) =>
          row && (
            <div key={row[0]} className={cls("info-list__row", { look })}>
              <dt className={cls("info-list__name", { look })}>{row[0]}</dt>
              <dd className={cls("info-list__value", { look })}>{row[1] || "없음"}</dd>
            </div>
          ),
      )}
    </dl>
  );
}
