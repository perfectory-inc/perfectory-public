"use client";

import { FieldError } from "react-aria-components/FieldError";
import { Text } from "react-aria-components/Text";

/** 칸 하나를 살피는 데 필요한 것. `Form` 안에서 쓴다. */
export type FieldCheck = {
  /** 지금 빠졌거나 틀린 것, 무엇을 하면 되는지로: 「매매가를 적어 주세요」. 할 일을 눌렀을 때와 고친 칸을 떠날 때 칸 밑에 보인다. */
  check?: string | undefined;
  /** 서버가 이 칸을 두고 거절하면 `Form` 의 `errors` 에서 이 이름으로 찾는다. */
  name?: string;
};

export const checked = ({ check, name }: FieldCheck) => ({
  validationBehavior: "native" as const,
  validate: () => check,
  ...(name ? { name } : {}),
});

/** 칸 밑의 한 줄. 틀렸으면 도움말 대신 고칠 말이 온다. */
export function FieldNote({
  help,
  bad,
  missing,
}: {
  help?: string | undefined;
  bad: boolean;
  /** 아무것도 고르지 않았을 때 브라우저의 글 대신 할 말. */
  missing?: string | undefined;
}) {
  return (
    <>
      {help && !bad ? (
        <Text slot="description" className="field-note">
          {help}
        </Text>
      ) : null}
      <FieldError className="field-note field-note--bad">
        {({ validationErrors, validationDetails }) =>
          validationDetails.valueMissing && missing ? missing : validationErrors.join(" ")
        }
      </FieldError>
    </>
  );
}
