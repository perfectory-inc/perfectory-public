"use client";

import { Button, ErrorNumber, Result } from "@perfectory/ui";
import { useBroken } from "@perfectory/ui/broken";

export default function ErrorPage({ error }: { error: Error & { digest?: string } }) {
  const { number, again } = useBroken(error);
  return (
    <Result
      failed
      title="화면을 보여 드리지 못했습니다"
      description={
        <>
          다시 열어도 같으면 관리자에게 알려 주세요.
          {number && <ErrorNumber number={number} />}
        </>
      }
      action={<Button onPress={again}>다시 열기</Button>}
    />
  );
}
