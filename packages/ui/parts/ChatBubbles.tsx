"use client";

import { type ReactNode, useLayoutEffect, useRef } from "react";
import { cls } from "../cls";

export type ChatBubble = {
  id: string;
  text: string;
  /** 「오전 10:02」 */
  when: string;
  mine?: boolean;
  /** 상대가 읽은 내 글. */
  read?: boolean;
  /** 이 글부터 새 날이다: 「12월 24일」 */
  day?: string;
};

export type ChatBubblesProps = {
  /** 상대. 받은 글을 읽어 줄 때 이 이름이 앞에 온다. */
  who: string;
  items: ChatBubble[];
  /** 무엇에 대한 이야기인지. 글이 밀려도 위에 남는다. */
  about?: ReactNode;
  /** 아직 글이 없을 때의 말. */
  none?: string;
};

/** 주고받은 글. 구르는 자리(`Panel`) 바로 안에 놓는다. 새 글이 오면 내려가되, 지난 글을 읽는 중이면 그대로 둔다. */
export function ChatBubbles({ who, items, about, none }: ChatBubblesProps) {
  const chat = useRef<HTMLDivElement>(null);
  const atEnd = useRef(true);
  const last = items.at(-1);

  useLayoutEffect(() => {
    const box = chat.current?.closest(".scroll__box");
    if (!chat.current || !box) return;
    let was = 0;
    const seen = () => {
      const { scrollTop, scrollHeight, clientHeight } = box;
      if (scrollHeight - scrollTop - clientHeight < 2) atEnd.current = true;
      else if (scrollTop < was) atEnd.current = false;
      was = scrollTop;
    };
    // 글이 늘거나 자판이 올라와 자리가 줄어도 마지막 글이 보인다.
    const watch = new ResizeObserver(() => {
      if (atEnd.current) box.scrollTop = box.scrollHeight;
    });
    watch.observe(box);
    watch.observe(chat.current);
    box.addEventListener("scroll", seen);
    return () => {
      watch.disconnect();
      box.removeEventListener("scroll", seen);
    };
  }, []);

  // 내가 보낸 글은 어디를 읽고 있었든 보인다.
  // biome-ignore lint/correctness/useExhaustiveDependencies: 마지막 글이 바뀔 때만 본다.
  useLayoutEffect(() => {
    const box = chat.current?.closest(".scroll__box");
    if (!last?.mine || !box) return;
    atEnd.current = true;
    box.scrollTop = box.scrollHeight;
  }, [last?.id]);

  return (
    <div ref={chat} className="chat">
      {about ? <div className="chat__about">{about}</div> : null}
      <div role="log" aria-label={`${who} 대화`} className="chat__log">
        {items.length === 0 && none ? <p className="chat__none">{none}</p> : null}
        {items.map(({ id, text, when, mine, read, day }) => (
          <div key={id} className="chat__item">
            {day ? <p className="chat__day">{day}</p> : null}
            <div className={cls("chat__line", { mine })}>
              <p className={cls("chat__bubble", { mine })}>
                <span className="visually-hidden">{mine ? "나" : who}: </span>
                {text}
              </p>
              <span className="chat__when">{read ? `읽음 · ${when}` : when}</span>
            </div>
          </div>
        ))}
      </div>
    </div>
  );
}
