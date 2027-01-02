"use client";

import { Button, Result } from "@perfectory/ui";

export default function ErrorPage({ reset }: { reset: () => void }) {
  return <Result title="화면을 보여 드리지 못했습니다" action={<Button onPress={reset}>다시 시도</Button>} />;
}
