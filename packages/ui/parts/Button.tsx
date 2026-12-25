"use client";

import type { ReactNode } from "react";
import { Button as Base, type ButtonProps as BaseProps } from "react-aria-components/Button";
import { cls } from "../cls";

/** 누르면 하는 일. 없으면 타입이 막는다: 눌러도 아무 일이 없는 단추가 화면에 오르지 않는다. */
export type Act =
  /** `Popover`, `Menu` 의 `trigger` 에 놓는 단추. 여는 일은 그쪽이 한다. */
  { opens: true; onPress?: never } | { onPress: NonNullable<BaseProps["onPress"]>; opens?: never };

export type ButtonProps = Pick<BaseProps, "form" | "autoFocus" | "aria-label" | "slot"> & {
  color?: "brand" | "danger" | "neutral";
  variant?: "fill" | "weak";
  /** 폭을 다 쓴다. */
  block?: boolean;
  /** 점 셋으로 기다림을 보인다. 누름을 받지 않고 초점은 그대로다. */
  loading?: boolean;
  /** 글 왼쪽의 아이콘. */
  icon?: ReactNode;
  children: ReactNode;
} /** 화면의 큰 단추는 회색으로 죽여 두지 않는다. `Form` 안에서 `type="submit"` 으로 두면 빠진 것을 말해 준다. */ & (
    | { size: "l" | "xl"; disabled?: never }
    | { size?: "s" | "m"; disabled?: boolean }
  ) &
  ({ type: "submit"; onPress?: never; opens?: never } | (Act & { type?: "button" }));

/** 할 일을 하는 버튼. 한 화면에 채운 것은 하나다. */
export function Button({
  size = "m",
  color = "brand",
  variant = "fill",
  block,
  loading = false,
  disabled = false,
  icon,
  opens: _,
  children,
  ...rest
}: ButtonProps) {
  const fill = variant === "fill";
  return (
    <Base
      {...rest}
      isDisabled={disabled}
      isPending={loading}
      className={(state) =>
        `${cls("pressable")} ${cls("button", { size, look: `${color}-${variant}`, block }, state)}`
      }
    >
      <span className={cls("button__content", { hidden: loading })}>
        {icon}
        {children}
      </span>
      {loading ? (
        <span className="button__dots" aria-hidden="true">
          <span className={cls("button__dot", { "on-fill": fill })} />
          <span className={cls("button__dot", { "on-fill": fill, at: "2" })} />
          <span className={cls("button__dot", { "on-fill": fill, at: "3" })} />
        </span>
      ) : null}
    </Base>
  );
}
