"use client";

import type { ReactNode } from "react";
import { Form as Base } from "react-aria-components/Form";

export type FormProps = {
  /** 빠진 것도 틀린 것도 없을 때만 부른다. 두 번 빠르게 누르면 두 번 부르니, 보내는 일은 `useSend` 로 한다. */
  onSubmit: () => void;
  /** 서버가 칸을 두고 거절한 말, 칸의 `name` 으로. 그 칸을 고치면 사라진다. */
  errors?: Record<string, string>;
  children: ReactNode;
};

/**
 * 적고 고르는 칸과 할 일의 단추(`type="submit"`)를 감싼다. 단추는 늘 눌린다. 빠진 것이 있으면
 * 첫 칸으로 옮겨 가고, 칸마다 자기 `check` 를 밑에 보인다.
 */
export function Form({ onSubmit, errors, children }: FormProps) {
  return (
    <Base
      className="form"
      {...(errors ? { validationErrors: errors } : {})}
      onSubmit={(event) => {
        event.preventDefault();
        // 창은 화면 밖에 그려져도 React 에서는 연 양식의 안이다.
        event.stopPropagation();
        onSubmit();
      }}
    >
      {children}
    </Base>
  );
}
