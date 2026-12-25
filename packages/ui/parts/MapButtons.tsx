"use client";

import type { ReactNode } from "react";
import { Button } from "react-aria-components/Button";
import { cls } from "../cls";
import type { Act } from "./Button";
import { Icon, type IconName } from "./Icon";

/** 지도 위에 세로로 붙은 단추 묶음. */
export function MapButtons({ label, children }: { label: string; children: ReactNode }) {
  return (
    // biome-ignore lint/a11y/useSemanticElements: fieldset 은 적는 칸의 묶음이다.
    <div role="group" aria-label={label} className="map-buttons">
      {children}
    </div>
  );
}

export type MapButtonProps = {
  icon: IconName;
  /** 무엇을 하는 단추인지. */
  label: string;
  /** 그림 아래의 짧은 글. 그림만으로 모르는 것에 준다. `label` 에 이 글이 들어 있어야 한다. */
  text?: string;
  /** 켜고 끄는 단추면 지금 켜졌는지. */
  on?: boolean;
} & Act;

/** `MapButtons` 안에 놓는다. 창을 여는 것은 `Popover` 의 `trigger` 로 준다. */
export function MapButton({ icon, label, text, on, opens: _, ...rest }: MapButtonProps) {
  return (
    <Button
      {...rest}
      aria-label={label}
      {...(on === undefined ? {} : { "aria-pressed": on })}
      className={(state) =>
        `${cls("pressable", { size: "small" })} ${cls("map-buttons__button", { words: Boolean(text) }, { ...state, isSelected: on })}`
      }
    >
      <Icon name={icon} />
      {text}
    </Button>
  );
}
