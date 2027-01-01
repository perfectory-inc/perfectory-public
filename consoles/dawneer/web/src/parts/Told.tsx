import { PlatformError } from "@perfectory/platform";
import { ErrorNumber } from "@perfectory/ui";

import { UNKNOWN } from "../lib/refusal";

/** 하지 못한 까닭(`why`). 직원이 고칠 수 있는 것이 아니면, 그 요청을 기록에서 바로 찾을 오류 번호가 아래에 붙는다. */
export function Told({ error, why }: { error: unknown; why: string }) {
  const number = error instanceof PlatformError && (error.status >= 500 || why.endsWith(UNKNOWN)) ? error.requestId : undefined;
  return (
    <>
      {why}
      {number && <ErrorNumber number={number} />}
    </>
  );
}
