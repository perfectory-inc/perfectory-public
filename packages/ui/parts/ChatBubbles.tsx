"use client";

import {
  type ReactNode,
  type RefObject,
  useEffect,
  useEffectEvent,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { cls } from "../cls";
import { Button } from "./Button";

export type ChatBubble = {
  /** 화면이 만든 번호. 보내는 중인 글과 서버가 받은 글이 같은 번호라야 자리가 튀지 않는다. */
  id: string;
  text: string;
  /** 「오전 10:02」 */
  when: string;
  /** 여럿이 함께 답하는 쪽에서 쓴 사람: 「이도윤 소속공인중개사」. 이어 쓴 글에는 맨 위에 한 번만 보인다. */
  by?: string | undefined;
  mine?: boolean;
  /** 상대가 읽은 내 글. */
  read?: boolean;
  /** 아직 가지 않은 내 글. 보낸 글에는 없다. */
  state?: "sending" | "failed" | undefined;
  /** 다시 보내도 안 되는 까닭(`failed` 일 때). 있으면 「다시 보내기」가 없다. */
  why?: string | undefined;
  /** 이 글부터 새 날이다: 「12월 24일」 */
  day?: string;
};

export type ChatBubblesProps = {
  /** 상대. 받은 글을 읽어 줄 때 이 이름이 앞에 온다. */
  who: string;
  items: ChatBubble[];
  /** 못 보낸 글의 「다시 보내기」. 같은 번호로 다시 보낸다. */
  onResend: (id: string) => void;
  /** 더 옛날 글이 남아 있을 때만 준다. 위 끝에 가까워지면 부르고, 글이 붙을 때까지 다시 부르지 않는다. */
  earlier?: { onLoad: () => void; failed?: boolean } | undefined;
  /** 무엇에 대한 이야기인지. 글이 밀려도 위에 남는다. */
  about?: ReactNode;
  /** 아직 글이 없을 때의 말. */
  none?: string;
};

const boxOf = (chat: RefObject<HTMLElement | null>) => chat.current?.closest(".scroll__box");

/** 주고받은 글. 구르는 자리(`Panel`) 바로 안에 놓는다. 새 글이 오면 내려가되, 지난 글을 읽는 중이면 그대로 두고 알린다. */
export function ChatBubbles({ who, items, onResend, earlier, about, none }: ChatBubblesProps) {
  const chat = useRef<HTMLDivElement>(null);
  const log = useRef<HTMLDivElement>(null);
  const top = useRef<HTMLDivElement>(null);
  const atEnd = useRef(true);
  /** 맨 앞 글과 그 자리. 위에 글이 붙으면 이만큼 밀린 것이다. */
  const kept = useRef<{ line: Element; at: number }>(undefined);
  /** 이 글 앞의 것을 이미 불렀다. */
  const asked = useRef<string>(undefined);
  const [fresh, setFresh] = useState(false);
  const first = items[0]?.id ?? "";
  const last = items.at(-1);
  const failed = earlier?.failed ?? false;

  const placeOf = (line: Element) =>
    line.getBoundingClientRect().top - (chat.current?.getBoundingClientRect().top ?? 0);
  const keep = useEffectEvent(() => {
    const line = log.current?.querySelector(".chat__line");
    kept.current = line ? { line, at: placeOf(line) } : undefined;
  });
  const toEnd = (behavior: ScrollBehavior) => {
    const box = boxOf(chat);
    atEnd.current = true;
    setFresh(false);
    box?.scrollTo({ top: box.scrollHeight, behavior });
  };

  useLayoutEffect(() => {
    const box = boxOf(chat);
    if (!chat.current || !box) return;
    let was = 0;
    const seen = () => {
      const { scrollTop, scrollHeight, clientHeight } = box;
      if (scrollHeight - scrollTop - clientHeight < 2) {
        atEnd.current = true;
        setFresh(false);
      } else if (scrollTop < was) atEnd.current = false;
      was = scrollTop;
    };
    // 글이 늘거나 자판이 올라와 자리가 줄어도 마지막 글이 보인다.
    const watch = new ResizeObserver(() => {
      if (atEnd.current) box.scrollTop = box.scrollHeight;
      keep();
    });
    watch.observe(box);
    watch.observe(chat.current);
    box.addEventListener("scroll", seen);
    return () => {
      watch.disconnect();
      box.removeEventListener("scroll", seen);
    };
  }, []);

  // 옛 글이 위에 붙어도 읽던 줄은 제자리다. 브라우저마다 달라서 브라우저의 것은 끄고(web/base.css) 여기서 한다.
  useLayoutEffect(() => {
    const box = boxOf(chat);
    if (box && kept.current?.line.isConnected && !atEnd.current)
      box.scrollTop += placeOf(kept.current.line) - kept.current.at;
    keep();
  });

  // 내가 보낸 글은 어디를 읽고 있었든 보인다.
  // biome-ignore lint/correctness/useExhaustiveDependencies: 마지막 글이 바뀔 때만 본다.
  useLayoutEffect(() => {
    if (last?.mine) toEnd("instant");
    else if (last && !atEnd.current) setFresh(true);
  }, [last?.id]);

  const load = useEffectEvent(() => {
    if (!earlier || asked.current === first) return;
    asked.current = first;
    earlier.onLoad();
  });
  // biome-ignore lint/correctness/useExhaustiveDependencies: 글이 붙고도 위 끝이 보이면 이어서 부른다.
  useEffect(() => {
    if (!top.current || failed) return;
    const watch = new IntersectionObserver((seen) => seen.at(-1)?.isIntersecting && load(), {
      root: boxOf(chat) ?? null,
      rootMargin: "400px 0px 0px",
    });
    watch.observe(top.current);
    return () => watch.disconnect();
  }, [first, Boolean(earlier), failed]);

  return (
    <div ref={chat} className="chat">
      {about ? <div className="chat__about">{about}</div> : null}
      {earlier ? (
        <div ref={top} className="chat__earlier">
          {failed ? "지난 글을 못 불러왔어요" : "지난 글을 불러오고 있어요"}
          {failed ? (
            <Button size="s" color="neutral" variant="weak" onPress={earlier.onLoad}>
              다시 불러오기
            </Button>
          ) : null}
        </div>
      ) : null}
      <div ref={log} role="log" aria-label={`${who} 대화`} tabIndex={-1} className="chat__log">
        {items.length === 0 && none ? <p className="chat__none">{none}</p> : null}
        {items.map((said, at) => (
          <Said
            key={said.id}
            {...said}
            by={!said.day && items[at - 1]?.by === said.by ? undefined : said.by}
            who={who}
            onResend={onResend}
          />
        ))}
      </div>
      {fresh ? (
        <div className="chat__fresh">
          <div className="chat__fresh-button">
            <Button
              size="s"
              color="neutral"
              onPress={() => {
                const still = matchMedia("(prefers-reduced-motion: reduce)").matches;
                toEnd(still ? "instant" : "smooth");
                // 단추가 사라져도 초점이 갈 곳이 있다.
                log.current?.focus({ preventScroll: true });
              }}
            >
              새 글 보기
            </Button>
          </div>
        </div>
      ) : null}
    </div>
  );
}

function Said({
  id,
  text,
  when,
  by,
  mine,
  read,
  state,
  why,
  day,
  who,
  onResend,
}: ChatBubble & Pick<ChatBubblesProps, "who" | "onResend">) {
  const failed = state === "failed";
  return (
    <div className="chat__item">
      {day ? <p className="chat__day">{day}</p> : null}
      {by ? <p className={cls("chat__by", { mine })}>{by}</p> : null}
      <div className={cls("chat__line", { mine })}>
        <p className={cls("chat__bubble", { mine })}>
          <span className="visually-hidden">{mine ? "나" : who}: </span>
          {text}
        </p>
        {failed ? null : (
          <span className="chat__when">{state ? "보내는 중" : read ? `읽음 ${when}` : when}</span>
        )}
      </div>
      {failed ? (
        <div className="chat__failed">
          {why ?? "못 보냈어요"}
          {why ? null : (
            <Button size="s" color="neutral" variant="weak" onPress={() => onResend(id)}>
              다시 보내기
            </Button>
          )}
        </div>
      ) : null}
    </div>
  );
}
