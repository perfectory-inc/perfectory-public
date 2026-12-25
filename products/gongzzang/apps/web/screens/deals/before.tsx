/** @jsxImportSource @perfectory/ui */
"use client";

import type { DealNotice } from "@perfectory/platform/member";
import type { UseQueryResult } from "@tanstack/react-query";
import { WaitingPanel, waitOn } from "../frame/waiting-panel";
import { AskingBoard } from "../sell/asking-board";
import { Closed } from "./terms";

type Read = {
  readonly data: unknown;
  readonly isPending: boolean;
  readonly isError: boolean;
  readonly refetch: () => unknown;
};

export const areRead = (reads: readonly Read[]): boolean =>
  reads.every(({ data }) => data !== undefined);

/** 묻기 전의 판: 읽는 동안, 읽지 못했을 때, 그리고 아직 의뢰를 받지 않을 때. */
export function Before({
  title,
  way,
  notice,
  reads,
  going = false,
}: {
  readonly title: string;
  readonly way: { readonly onBack?: () => void; readonly onClose?: () => void };
  readonly notice: UseQueryResult<DealNotice | null>;
  readonly reads: readonly Read[];
  /** 다른 판으로 가고 있어요. */
  readonly going?: boolean;
}): React.ReactElement {
  const left = [notice, ...reads].filter(({ data }) => data === undefined);
  const waiting = left.find(({ isError }) => isError) ?? left[0];
  const read = waiting
    ? { ...waitOn(waiting), loading: !waiting.isError }
    : { loading: going, failed: false, again: () => {} };
  return (
    <AskingBoard onMap={false}>
      {notice.data === null ? (
        <Closed title={title} way={way} />
      ) : (
        <WaitingPanel title={title} way={way} read={read} />
      )}
    </AskingBoard>
  );
}
