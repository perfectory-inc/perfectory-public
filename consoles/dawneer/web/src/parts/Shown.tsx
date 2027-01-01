import { formatNumber } from "@perfectory/korean";
import { Button, Result, Skeleton, Stack, Table, type TableProps, Text } from "@perfectory/ui";
import type { Pages, Read } from "@perfectory/ui/read";
import { type ReactNode, useState } from "react";
import { Failed } from "./Failed";
import { Told } from "./Told";

/** 못 읽었을 때의 말: 무엇을, 왜. */
export type Lost = { title: string; why: (error: Error) => string };

const Unread = ({ of: { title, why }, error, again }: { of: Lost; error: unknown; again: () => void }) => (
  <Failed title={title} why={<Told error={error} why={why(error as Error)} />} again={again} />
);

/** 읽은 것 하나. 기다리는 동안은 자리가, 못 읽었으면 까닭과 다시 시도가 보인다. */
export function Shown<T>({
  read,
  lost,
  waiting,
  children,
}: {
  read: Read<T>;
  lost: Lost;
  /** 기다리는 동안 무엇의 자리인지 읽어 준다. */
  waiting: string;
  children: (value: T) => ReactNode;
}) {
  return read.match<ReactNode>({
    waiting: () => (
      <div role="progressbar" aria-busy="true" aria-label={waiting}>
        <Skeleton size="block" />
      </div>
    ),
    lost: ({ error, again }) => <Unread of={lost} error={error} again={again} />,
    read: children,
  });
}

/** 한 쪽씩 이어 읽는 목록의 표. 다음 쪽을 못 읽어도 읽은 줄은 남는다. */
export function Listed<Row>({
  read,
  lost,
  none,
  hint,
  ...table
}: TableProps<Row> & {
  read: Read<Pages<unknown>>;
  lost: Lost;
  /** 한 줄도 없을 때의 말과, 그때 해 볼 것. */
  none: string;
  hint?: string | undefined;
}) {
  return read.match<ReactNode>({
    waiting: () => <Table {...table} rows={undefined} />,
    lost: ({ error, again }) => <Unread of={lost} error={error} again={again} />,
    read: (pages) => (
      <>
        {table.rows?.length === 0 ? <Result title={none} {...(hint && { description: hint })} /> : <Table {...table} />}
        {pages.match<ReactNode>({
          whole: () => null,
          more: (_, next, busy) => (
            <Stack row>
              <Button size="s" color="neutral" variant="weak" loading={busy} onPress={next}>
                더 보기
              </Button>
            </Stack>
          ),
          lost: (_, again) => (
            <Stack row wrap gap="8" align="center">
              <Text typography="body-small" color="danger" role="alert">
                다음 것을 불러오지 못했습니다.
              </Text>
              <Button size="s" color="neutral" variant="weak" onPress={again}>
                다시 시도
              </Button>
            </Stack>
          ),
        })}
      </>
    ),
  });
}

const FIRST = 50;

/** 다 받아 둔 목록의 표. 처음에는 앞의 것만 그리고, 「더 보기」로 늘린다. */
export function Held<Row>({ rows, none, ...table }: TableProps<Row> & { rows: readonly Row[]; none: string }) {
  const [many, setMany] = useState(FIRST);
  if (rows.length === 0) return <Result title={none} />;
  return (
    <>
      <Table {...table} rows={rows.slice(0, many)} />
      <Stack row wrap gap="12" align="center">
        <Text typography="caption" color="tertiary">
          {rows.length > many ? `${formatNumber(rows.length)}개 가운데 ${formatNumber(many)}개를 보고 있습니다.` : `모두 ${formatNumber(rows.length)}개입니다.`}
        </Text>
        {rows.length > many && (
          <Button size="s" color="neutral" variant="weak" onPress={() => setMany(many + FIRST)}>
            더 보기
          </Button>
        )}
      </Stack>
    </>
  );
}
