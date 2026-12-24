"use client";

import type { ReactElement, ReactNode } from "react";
import { Dialog, DialogTrigger } from "react-aria-components/Dialog";
import { Popover as Base, type PopoverProps as BaseProps } from "react-aria-components/Popover";
import { cls } from "../cls";
import { SheetWindow } from "./BottomSheet";
import { useEscape } from "./escape";
import { useNarrow } from "./useNarrow";
import { Window } from "./Window";

export type PopoverProps = {
  /** 누르면 여는 것: `Chip`, `IconButton`, `Button`. */
  trigger: ReactElement;
  title: string;
  children: ReactNode;
  /** 아래에 늘 붙어 있는 단추들. `close` 를 부르면 닫힌다. */
  footer?: (close: () => void) => ReactNode;
  /** 고를 것이 많은 창. */
  wide?: boolean;
  placement?: NonNullable<BaseProps["placement"]>;
};

/** 누른 것 곁에 뜨는 창. 뒤의 지도를 막지 않아서, 지도를 움직여도 열려 있다. 휴대폰에서는 아래에서 올라온다. */
export function Popover({
  trigger,
  title,
  children,
  footer,
  wide,
  placement = "bottom start",
}: PopoverProps) {
  if (useNarrow())
    return (
      <DialogTrigger>
        {trigger}
        <SheetWindow title={title} footer={footer}>
          {children}
        </SheetWindow>
      </DialogTrigger>
    );
  return (
    <DialogTrigger>
      {trigger}
      <Base
        isNonModal
        placement={placement}
        offset={8}
        className={({ isEntering, isExiting }) =>
          cls("popover", { window: true }, { isEntering, isExiting })
        }
      >
        {({ isExiting }) => (
          <Dialog className={cls("popover__in", { wide })}>
            {({ close }) => (
              <>
                <Escape open={!isExiting} close={close} />
                <Window title={title} onClose={close} footer={footer?.(close)}>
                  {children}
                </Window>
              </>
            )}
          </Dialog>
        )}
      </Base>
    </DialogTrigger>
  );
}

/** 지도를 만져 초점이 창 밖에 있어도 Esc 로 닫힌다. */
function Escape({ open, close }: { open: boolean; close: () => void }) {
  useEscape(open, close);
  return null;
}
