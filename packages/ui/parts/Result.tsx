import type { ReactNode } from "react";
import { Text } from "./Text";

export type ResultProps = {
  title: string;
  description?: ReactNode;
  /** 다음에 할 일 하나. */
  action?: ReactNode;
  /** 실패는 화면 읽는 기기가 바로 읽는다. */
  failed?: boolean;
};

/** 보여 줄 것이 없거나 실패했을 때 그 자리에 놓는다. */
export function Result({ title, description, action, failed }: ResultProps) {
  return (
    <div className="result" role={failed ? "alert" : "status"}>
      <Text typography="body" strong>
        {title}
      </Text>
      {description ? (
        <Text typography="body-small" color="tertiary">
          {description}
        </Text>
      ) : null}
      {action}
    </div>
  );
}
