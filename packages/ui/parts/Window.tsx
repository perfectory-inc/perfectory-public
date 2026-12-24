"use client";

import type { ReactNode } from "react";
import { Heading } from "react-aria-components/Heading";
import { IconButton } from "./IconButton";
import { Scroll } from "./Scroll";

/** 뜨는 창의 안: 제목과 X, 움직이는 몸통, 아래에 붙은 단추들. */
export function Window({
  title,
  onClose,
  footer,
  children,
}: {
  title: string;
  onClose: () => void;
  footer?: ReactNode;
  children: ReactNode;
}) {
  return (
    <>
      <div className="popover__head">
        <Heading slot="title" level={2} className="popover__title">
          {title}
        </Heading>
        <IconButton icon="close" label="닫기" onPress={onClose} />
      </div>
      <Scroll>
        <div className="popover__body">{children}</div>
      </Scroll>
      {footer ? <div className="popover__foot">{footer}</div> : null}
    </>
  );
}
