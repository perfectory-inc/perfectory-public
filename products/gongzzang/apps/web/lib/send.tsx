/** @jsxImportSource @perfectory/ui */
"use client";

import { Alert, Text, toast } from "@perfectory/ui";
import { type How, type Sending, useSend as useSending } from "@perfectory/ui/send";
import type { ReactNode } from "react";
import { notDone } from "@/lib/api/not-done";
import { useWhy } from "@/lib/members/use-refusal";

/** 못 했을 때 말하는 곳. */
export type Telling =
  | {
      /** `"here"` 는 화면이 `alert`, `line`, `said` 가운데 하나를 그리고, `"toast"` 는 잠깐 떠요. */
      readonly tells: "here" | "toast";
      /** 이유를 모를 때의 말. */
      readonly failed: string;
      /** 이유 위의 제목. */
      readonly title?: string;
      /** 이유. 안 주면 회원 서비스와 공짱 서버가 거절한 이유예요. */
      readonly why?: (error: unknown) => string | undefined;
    }
  | {
      /**
       * `"apart"` 는 이유마다 다음에 할 일이 달라 화면이 `error` 를 자기 부품에 넣어요. `"nothing"` 은 못 해도 회원이
       * 할 일도 잃은 것도 없는 일이에요.
       */
      readonly tells: "apart" | "nothing";
    };

/**
 * 서비스에 보내는 일 하나. 화면은 늘 이것으로 보내요: 누른 값을 보이고, 안 되면 되돌리고, 못 한 이유와 요청 번호를 말하고,
 * 보내는 동안 단추를 돌리는 것이 모두 여기서 정해져요.
 */
export function useSend<Value = void, Answer = unknown>(
  how: How<Value, Answer> & Telling,
): Sending<Value, Answer> & {
  /** 못 한 이유와 요청 번호. 창처럼 말할 자리가 따로 있는 것에 넣어요. 못 한 것이 없으면 null. */
  readonly said: ReactNode;
  /** `said` 를 담은 빨간 상자. */
  readonly alert: ReactNode;
  /** `said` 를 적은 빨간 글 한 줄. 묻는 창의 단추 위처럼 좁은 자리에 써요. */
  readonly line: ReactNode;
} {
  const known = useWhy();
  const words = (error: unknown) =>
    "failed" in how ? notDone(error, how.failed, (how.why ?? known)(error)) : null;
  const sending = useSending({
    ...how,
    refused: (error, value) => {
      if (how.tells === "toast") toast(words(error), { done: false });
      return how.refused?.(error, value);
    },
  });
  const said = sending.error ? words(sending.error) : null;
  return {
    ...sending,
    said,
    alert: said && (
      <div role="alert">
        <Alert color="red" icon="warning" {...("title" in how && { title: how.title })}>
          {said}
        </Alert>
      </div>
    ),
    line: said && (
      <Text as="p" typography="body-small" color="danger" role="alert">
        {said}
      </Text>
    ),
  };
}
