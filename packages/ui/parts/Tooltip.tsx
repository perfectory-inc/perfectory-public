"use client";

import type { ReactElement } from "react";
import { Tooltip as Base, TooltipTrigger } from "react-aria-components/Tooltip";
import { cls } from "../cls";

export type TooltipProps = {
  /** 짧은 풀이. 휴대폰에는 올리는 것이 없으니, 이것이 없어도 쓸 수 있어야 한다. */
  text: string;
  /** 올리거나 초점이 가면 풀이가 뜨는 단추 하나. */
  children: ReactElement;
};

/** 단추에 올리면 곁에 뜨는 풀이. */
export function Tooltip({ text, children }: TooltipProps) {
  return (
    <TooltipTrigger delay={400} closeDelay={100}>
      {children}
      <Base
        offset={6}
        className={({ isEntering, isExiting }) => cls("tooltip", {}, { isEntering, isExiting })}
      >
        {text}
      </Base>
    </TooltipTrigger>
  );
}
