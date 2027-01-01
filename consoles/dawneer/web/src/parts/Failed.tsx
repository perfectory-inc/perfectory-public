import { Button, Result } from "@perfectory/ui";
import type { ReactNode } from "react";

/** 불러오지 못한 자리: 까닭과 다시 시도. */
export function Failed({ title, why, again }: { title: string; why: ReactNode; again: () => void }) {
  return (
    <Result
      failed
      title={title}
      description={why}
      action={
        <Button size="s" color="neutral" variant="weak" onPress={again}>
          다시 시도
        </Button>
      }
    />
  );
}
