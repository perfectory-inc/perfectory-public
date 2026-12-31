"use client";

import { usePresence } from "motion/react";
import { type ReactNode, useEffect, useRef, useState } from "react";
import { ProgressBar } from "react-aria-components/ProgressBar";
import { cls } from "../cls";
import { useEscape } from "./escape";
import { useNextQuestion, useReturnFocus } from "./focus";
import { IconButton } from "./IconButton";
import { watchKeyboard } from "./keyboard";
import { LostNote } from "./lost";
import { PanelAsk, type PanelQuestion } from "./PanelAsk";
import { type PanelAside, PanelBody, type PanelCards } from "./PanelBody";
import { passedName } from "./PanelName";

export type PanelProps<Sort extends string = string> = {
  /**
   * 닫으면 옅어지며 사라진다. 사라지는 동안에는 마지막 내용이 그대로 보인다.
   * 다른 판으로 바뀌는 자리는 `open` 없이 `AnimatePresence` 안에 `key` 를 주고 놓는다.
   */
  open?: boolean;
  /** 글이면 판의 제목이다. 갈래를 고르는 부품을 놓으면 `label` 로 이름을 준다. */
  title: ReactNode;
  label?: string;
  /** 머리 왼쪽의 화살표. */
  onBack?: () => void;
  /** 머리 오른쪽 끝의 X. */
  onClose?: () => void;
  /** 닫기 왼쪽에 놓는 단추들. */
  actions?: ReactNode;
  /** 아래에 늘 붙어 있는 단추들. */
  footer?: ReactNode;
  /** 아래 단추들 바로 위의 한마디: 수수료, 보내지 못한 까닭. */
  note?: ReactNode;
  /** 여러 단계 가운데 지금이 몇째인지. 머리 바로 아래의 막대다. */
  progress?: { at: number; of: number };
  /** 있는 동안 판 안에서 아래부터 올라와 묻는다. */
  ask?: PanelQuestion | undefined;
} & (
  | {
      /** 흰 몸통. `PanelSection` 을 늘어놓는다. */
      children: ReactNode;
      /** 주면 판이 두 배로 넓어지고, 오른쪽 절반에 회색 몸통이 따로 움직인다. */
      aside?: PanelAside;
      cards?: never;
    }
  | {
      /** 회색 몸통. 카드만 놓을 수 있다. */
      cards: PanelCards<Sort>;
      children?: never;
      aside?: never;
    }
);

/** 지도 위에 떠 있는 판. 화면의 한 구역이고, 뒤를 막지 않는다. 높이는 놓인 자리를 채운다. */
export function Panel<Sort extends string>(props: PanelProps<Sort>) {
  const [here, gone] = usePresence();
  const open = (props.open ?? true) && here;
  const [shown, setShown] = useState(open);
  const [scrolled, setScrolled] = useState(false);
  const [passed, setPassed] = useState<string>();
  const box = useRef<HTMLElement>(null);
  const last = useRef(props);
  if (open) last.current = props;
  if (open && !shown) setShown(true);

  useEscape(open, props.ask?.onClose ?? props.onBack ?? props.onClose);

  useReturnFocus(open, box);
  useNextQuestion(open, box);
  useEffect(watchKeyboard, []);
  useEffect(() => {
    if (!here && !shown) gone?.();
  }, [here, shown, gone]);

  if (!open && !shown) return null;
  const { title, label, footer, note, progress, ask, cards, aside, children } = last.current;
  return (
    <section
      ref={box}
      aria-label={label ?? (typeof title === "string" ? title : undefined)}
      inert={!open}
      className={cls("panel", { leaving: !open, wide: Boolean(aside) })}
      onAnimationEnd={(event) => {
        if (!open && event.target === event.currentTarget) setShown(false);
      }}
    >
      <div className="panel__main" inert={Boolean(ask)}>
        <Head {...last.current} scrolled={scrolled} passed={passed} />
        {progress ? <Progress {...progress} /> : null}
        <LostNote />
        <PanelBody
          {...{ cards, aside, children }}
          onScrolled={(away) => {
            setScrolled(away);
            setPassed(passedName(box.current));
          }}
        />
        {footer || note ? (
          <footer className="panel__foot">
            {note}
            {footer ? <div className="panel__buttons">{footer}</div> : null}
          </footer>
        ) : null}
      </div>
      <PanelAsk question={ask} />
    </section>
  );
}

function Head({
  title,
  label,
  onBack,
  onClose,
  actions,
  scrolled,
  passed,
}: Pick<PanelProps, "title" | "label" | "onBack" | "onClose" | "actions"> & {
  scrolled: boolean;
  /** 위로 굴러 나간 이름. 제목의 자리에 대신 보인다. */
  passed: string | undefined;
}) {
  return (
    <header className={cls("panel__head", { back: Boolean(onBack), scrolled })}>
      {onBack ? <IconButton icon="back" label="뒤로" onPress={onBack} /> : null}
      <div className="panel__title">
        {typeof title === "string" ? (
          <h2 className="panel__name">{passed ?? title}</h2>
        ) : (
          <>
            {label ? <h2 className="visually-hidden">{label}</h2> : null}
            {title}
          </>
        )}
      </div>
      {actions}
      {onClose ? <IconButton icon="close" label="닫기" onPress={onClose} /> : null}
    </header>
  );
}

function Progress({ at, of }: { at: number; of: number }) {
  return (
    <ProgressBar
      aria-label="진행"
      value={at}
      maxValue={of}
      valueLabel={`${of}단계 가운데 ${at}단계`}
      className="panel__progress"
    >
      <div className="panel__progress-fill" style={{ width: `${(at / of) * 100}%` }} />
    </ProgressBar>
  );
}
