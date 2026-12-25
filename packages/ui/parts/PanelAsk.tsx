"use client";

import { type ReactNode, useEffect, useId, useRef, useState } from "react";
import { cls } from "../cls";
import { useReturnFocus } from "./focus";
import { IconButton } from "./IconButton";
import { Text } from "./Text";
import { useNoToast } from "./Toast";

export type PanelQuestion = {
  title: string;
  description?: ReactNode;
  /** 하지 않고 닫는다: X, Esc, 어두운 곳을 누름. */
  onClose: () => void;
  /** 고를 것이나 단추들. */
  children: ReactNode;
};

/** 판 안에서 아래부터 올라와 묻는다. 그 판만 막고, 지도와 다른 판은 그대로 쓴다. Esc 는 판이 듣는다. */
export function PanelAsk({ question }: { question: PanelQuestion | undefined }) {
  const open = question !== undefined;
  const [shown, setShown] = useState(open);
  const last = useRef(question);
  const box = useRef<HTMLDivElement>(null);
  const [name, about] = [useId(), useId()];
  if (open) last.current = question;
  if (open && !shown) setShown(true);

  useNoToast(open);
  useReturnFocus(open, box);
  useEffect(() => {
    if (open) box.current?.focus({ preventScroll: true });
  }, [open]);

  if ((!open && !shown) || !last.current) return null;
  const { title, description, onClose, children } = last.current;
  return (
    <div
      className={cls("panel-ask", { leaving: !open })}
      inert={!open}
      onPointerDown={(event) => {
        if (event.target === event.currentTarget) onClose();
      }}
      onAnimationEnd={(event) => {
        if (!open && event.target === event.currentTarget) setShown(false);
      }}
    >
      <div
        ref={box}
        role="dialog"
        aria-labelledby={name}
        {...(description ? { "aria-describedby": about } : {})}
        tabIndex={-1}
        className="panel-ask__sheet"
      >
        <div className="panel-ask__head">
          <div className="panel-ask__words">
            <h2 id={name} className="panel__name">
              {title}
            </h2>
            {description ? (
              <div id={about}>
                <Text typography="caption" color="tertiary">
                  {description}
                </Text>
              </div>
            ) : null}
          </div>
          <IconButton icon="close" label="닫기" onPress={onClose} />
        </div>
        {children}
      </div>
    </div>
  );
}
