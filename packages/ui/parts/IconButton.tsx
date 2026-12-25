"use client";

import { Button } from "react-aria-components/Button";
import { cls } from "../cls";
import type { Act } from "./Button";
import { Icon, type IconName } from "./Icon";

export type IconButtonProps = {
  icon: IconName;
  /** 무엇을 하는 단추인지. 화면에는 없고 화면 읽는 기기가 읽는다. */
  label: string;
  size?: "s" | "m" | "l";
  /** `weak` 는 옅은 바탕, `float` 는 사진이나 지도 위에 뜨는 흰 바탕. */
  variant?: "clear" | "weak" | "float";
  /** 켜고 끄는 단추면 지금 켜졌는지. 켜지면 그림의 속이 찬다. */
  on?: boolean;
  disabled?: boolean;
} & Act;

/** 그림만 있는 단추. */
export function IconButton({
  icon,
  label,
  size = "m",
  variant = "clear",
  on,
  disabled = false,
  opens: _,
  ...rest
}: IconButtonProps) {
  return (
    <Button
      {...rest}
      aria-label={label}
      isDisabled={disabled}
      {...(on === undefined ? {} : { "aria-pressed": on })}
      className={(state) =>
        `${cls("pressable", { size: "small" })} ${cls("icon-button", { size, variant: variant === "clear" ? undefined : variant, on }, state)}`
      }
    >
      <Icon name={icon} size={size === "s" ? 16 : 20} filled={on ?? false} />
    </Button>
  );
}
