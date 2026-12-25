"use client";

import { Fragment, type ReactNode } from "react";
import { cls } from "../cls";
import { Stack } from "./Layout";
import { Skeleton } from "./Skeleton";
import { useNarrow } from "./useNarrow";

export type Column<Row> = {
  title: string;
  /** 숫자는 오른쪽에 맞춘다. */
  align?: "end";
  nowrap?: boolean;
  /** 글이 긴 칸. 좁은 화면에서도 찌그러지지 않는다. */
  wide?: boolean;
  /** 그 줄의 이름인 칸. */
  rowHeader?: boolean;
  /** 제목이 화면에 없어도 되는 칸(여는 버튼). 화면 읽는 기기는 읽는다. */
  untitled?: boolean;
  /** 좁은 화면에서는 그 줄 아래로 내려온다: 단추, 고를 것 여럿. 표를 옆으로 밀지 않아도 눌린다. */
  drops?: boolean;
  cell: (row: Row, at: number) => ReactNode;
};
export type TableProps<Row> = {
  /** 무엇의 표인지. 화면 읽는 기기가 읽는다. */
  label: string;
  columns: Column<Row>[];
  /** 아직 안 왔으면 `undefined`: 자리만 보인다. */
  rows: Row[] | undefined;
  rowKey: (row: Row, at: number) => string | number;
  /** 펼친 줄 아래에 표의 폭으로 보일 것. 펼치지 않은 줄은 `null`. */
  opened?: (row: Row, at: number) => ReactNode;
  /** 옆에 열려 있는 줄. */
  current?: (row: Row) => boolean;
  /** 칸이 적으면 폭을 다 쓰지 않는다. */
  fit?: boolean;
};

const CURRENT = { "aria-current": true, className: "table__row--current" } as const;

/** 좁으면 표만 옆으로 밀린다. */
export function Table<Row>({
  label,
  columns: all,
  rows,
  rowKey,
  opened,
  current,
  fit,
}: TableProps<Row>) {
  const narrow = useNarrow();
  const columns = narrow ? all.filter(({ drops }) => !drops) : all;
  const under = (row: Row, at: number) => {
    const dropped = narrow ? all.filter(({ drops }) => drops) : [];
    const parts = [...dropped.map(({ cell }) => cell(row, at)), opened?.(row, at)].filter(Boolean);
    if (parts.length < 2) return parts[0];
    return (
      <Stack gap="12">
        {parts.map((part, order) => (
          // biome-ignore lint/suspicious/noArrayIndexKey: 칸의 순서는 바뀌지 않는다.
          <div key={order}>{part}</div>
        ))}
      </Stack>
    );
  };
  return (
    // biome-ignore lint/a11y/noNoninteractiveTabindex: 옆으로 미는 칸은 키보드로도 밀 수 있어야 한다
    <section className="table-scroll" aria-label={label} tabIndex={0}>
      <table className={cls("table", { fit })} aria-busy={rows === undefined}>
        <thead>
          <tr>
            {columns.map(({ title, align, untitled }, column) => (
              <th
                key={title}
                scope="col"
                className={cls("table__cell", { head: true, align, first: column === 0 })}
              >
                {untitled ? <span className="visually-hidden">{title}</span> : title}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {rows === undefined
            ? [1, 2, 3, 4, 5].map((at) => (
                <tr key={at}>
                  {columns.map(({ title }, column) => (
                    <td key={title} className={cls("table__cell", { first: column === 0 })}>
                      <Skeleton />
                    </td>
                  ))}
                </tr>
              ))
            : rows.map((row, at) => {
                const below = under(row, at);
                return (
                  <Fragment key={rowKey(row, at)}>
                    <tr {...(current?.(row) ? CURRENT : {})}>
                      {columns.map(({ title, align, nowrap, wide, rowHeader, cell }, column) => {
                        const className = cls("table__cell", {
                          align,
                          nowrap,
                          wide,
                          first: column === 0,
                          opened: Boolean(below),
                        });
                        return rowHeader ? (
                          <th key={title} scope="row" className={className}>
                            {cell(row, at)}
                          </th>
                        ) : (
                          <td key={title} className={className}>
                            {cell(row, at)}
                          </td>
                        );
                      })}
                    </tr>
                    {below ? (
                      <tr>
                        <td
                          colSpan={columns.length}
                          className={cls("table__cell", { first: true, below: true })}
                        >
                          <div className="table__below">{below}</div>
                        </td>
                      </tr>
                    ) : null}
                  </Fragment>
                );
              })}
        </tbody>
      </table>
    </section>
  );
}
