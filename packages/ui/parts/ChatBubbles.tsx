"use client";

import {
  type ReactElement,
  type ReactNode,
  type RefObject,
  useEffect,
  useEffectEvent,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { Button as Press } from "react-aria-components/Button";
import { cls } from "../cls";
import { Button } from "./Button";
import { Dots } from "./Dots";
import { IconButton } from "./IconButton";
import { Menu, type MenuProps } from "./Menu";
import { PhotoViewer } from "./PhotoViewer";

export type ChatPhoto = {
  id: string;
  /** 말풍선에 보이는 작은 그림의 주소. */
  src: string;
  /** 큰 그림의 주소. 눌러서 그 차례가 왔을 때만 부른다. */
  large: string;
  width: number;
  height: number;
};

export type ChatBubble = {
  /** 화면이 만든 번호. 보내는 중인 글과 서버가 받은 글이 같은 번호라야 자리가 튀지 않는다. */
  id: string;
  /** 사진만 보낸 글이면 비어 있다. */
  text: string;
  /** 글보다 위에 보인다. */
  photos?: ChatPhoto[];
  /** 이 글이 답하는 글. 말풍선 맨 위에 짧게 보인다. */
  quote?: { who: string; text: string } | undefined;
  /** 글 대신이거나 글 밑에 놓는 카드: 만날 약속, 매물. */
  card?: ReactNode;
  /** 지운 글. 글과 사진은 사라지고 지웠다는 말만 남는다. */
  gone?: boolean;
  /** 이 글에 할 수 있는 일: 신고하기, 지우기. */
  acts?: MenuProps["items"];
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
  /** 오른쪽에 선 쪽. 두 사람의 대화를 제삼자가 볼 때만 바꾼다. */
  me?: string;
  items: ChatBubble[];
  /** 못 보낸 글의 「다시 보내기」. 같은 번호로 다시 보낸다. */
  onResend: (id: string) => void;
  /** 더 옛날 글이 남아 있을 때만 준다. 위 끝에 가까워지면 부르고, 글이 붙을 때까지 다시 부르지 않는다. */
  earlier?: { onLoad: () => void; failed?: boolean } | undefined;
  /** 무엇에 대한 이야기인지. 글이 밀려도 위에 남는다. */
  about?: ReactNode;
  /** 아직 글이 없을 때의 말. */
  none?: string;
  /** 찾아온 글의 번호. 그 글을 가운데에 보이고 옅은 바탕을 깐다. */
  found?: string | undefined;
  /** 상대가 지금 글을 치고 있다. 낭독기는 칠 때마다 읽지 않고, 그 자리에 가면 읽는다. */
  typing?: boolean;
};

const boxOf = (chat: RefObject<HTMLElement | null>) => chat.current?.closest(".scroll__box");

/** 주고받은 글. 구르는 자리(`Panel`) 바로 안에 놓는다. 새 글이 오면 내려가되, 지난 글을 읽는 중이면 그대로 두고 알린다. */
export function ChatBubbles({
  who,
  me = "나",
  items,
  onResend,
  earlier,
  about,
  none,
  found,
  typing,
}: ChatBubblesProps) {
  const chat = useRef<HTMLDivElement>(null);
  const log = useRef<HTMLDivElement>(null);
  const top = useRef<HTMLDivElement>(null);
  const atEnd = useRef(true);
  /** 이미 본 마지막 글. 가렸다가 다시 보여도 새 글이 아니다. */
  const known = useRef<string>(undefined);
  /** 맨 앞 글과 그 자리. 위에 글이 붙으면 이만큼 밀린 것이다. */
  const kept = useRef<{ line: Element; at: number }>(undefined);
  /** 이 글 앞의 것을 이미 불렀다. */
  const asked = useRef<string>(undefined);
  const [fresh, setFresh] = useState(false);
  const [opened, setOpened] = useState<{ id: string; at: number }>();
  const shown = items.find(({ id }) => id === opened?.id)?.photos;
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
    if (known.current === last?.id) return;
    known.current = last?.id;
    if (last?.mine) toEnd("instant");
    else if (last && !atEnd.current) setFresh(true);
  }, [last?.id]);

  // 위의 것보다 뒤에 둔다: 마지막 글이 내 것이어도 찾아온 글이 보인다.
  useLayoutEffect(() => {
    const item = found && log.current?.querySelector(".chat__item--found");
    if (!item) return;
    atEnd.current = false;
    item.scrollIntoView({ block: "center" });
    keep();
  }, [found]);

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
            me={me}
            found={said.id === found}
            onResend={onResend}
            onOpen={(at) => setOpened({ id: said.id, at })}
          />
        ))}
      </div>
      {typing ? (
        <div className="chat__typing">
          <span className="chat__bubble">
            <span className="visually-hidden">{who} 입력 중</span>
            <Dots />
          </span>
        </div>
      ) : null}
      {opened && shown ? (
        <PhotoViewer
          label={`${who} 대화의 사진`}
          at={opened.at}
          onClose={() => setOpened(undefined)}
          photos={shown.map(({ src, large, width, height }, at) => ({
            show: (open) => (
              <img src={open ? large : src} alt={`사진 ${at + 1}`} width={width} height={height} />
            ),
          }))}
        />
      ) : null}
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

type SaidProps = ChatBubble &
  Pick<ChatBubblesProps, "who" | "onResend"> & {
    me: string;
    found: boolean;
    onOpen: (at: number) => void;
  };

function Said({ who, me, found, onResend, onOpen, ...said }: SaidProps) {
  const { id, mine, by, day, acts = [], state, why } = said;
  return (
    <div className={found ? "chat__item chat__item--found" : "chat__item"}>
      {day ? <p className="chat__day">{day}</p> : null}
      {by ? <p className={cls("chat__by", { mine })}>{by}</p> : null}
      {whatOf(said, onOpen).map((what, at, all) => (
        <div key={what.key} className={cls("chat__line", { mine })}>
          <div className="chat__what">
            {at === 0 ? <span className="visually-hidden">{mine ? me : who}: </span> : null}
            {what}
          </div>
          {at === all.length - 1 ? (
            <>
              {state === "failed" ? null : <span className="chat__when">{whenOf(said)}</span>}
              {acts.length > 0 ? (
                <span className="chat__acts">
                  <Menu
                    label="이 글에서 할 일"
                    trigger={<IconButton opens icon="more" size="s" label="이 글에서 할 일" />}
                    items={acts}
                  />
                </span>
              ) : null}
            </>
          ) : null}
        </div>
      ))}
      {state === "failed" ? (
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

const whenOf = ({ state, read, gone, when }: ChatBubble) =>
  state ? "보내는 중" : read && !gone ? `읽음 ${when}` : when;

/** 글 하나가 보이는 것들, 위에서부터 한 줄에 하나씩: 사진, 말풍선, 카드. 때는 마지막 것 바로 옆에 온다. */
function whatOf(
  { mine, text, photos = [], quote, card, gone }: ChatBubble,
  onOpen: SaidProps["onOpen"],
): ReactElement[] {
  if (gone) {
    return [
      <p key="text" className={cls("chat__bubble", { mine, gone })}>
        지운 글이에요
      </p>,
    ];
  }
  return [
    photos.length > 0 && <Photos key="photos" photos={photos} onOpen={onOpen} />,
    (text || quote) && (
      <p key="text" className={cls("chat__bubble", { mine })}>
        {quote ? (
          <span className={cls("chat__quote", { mine })}>
            <span className="chat__quote-who">{quote.who}에게 답장</span>
            <span className="chat__quote-text">{quote.text}</span>
          </span>
        ) : null}
        {text}
      </p>
    ),
    card && (
      <div key="card" className="chat__card">
        {card}
      </div>
    ),
  ].filter((what) => typeof what === "object" && what !== null);
}

/** 한 장은 제 모양대로, 여러 장은 네모 칸으로. */
function Photos({ photos, onOpen }: { photos: ChatPhoto[]; onOpen: (at: number) => void }) {
  const count = photos.length;
  const look = count === 1 ? "one" : count === 2 || count === 4 ? "two" : "three";
  return (
    <div className={cls("chat__photos", { look })}>
      {photos.map(({ id, src, width, height }, at) => (
        <Press
          key={id}
          aria-label={count > 1 ? `사진 ${count}장 가운데 ${at + 1} 크게 보기` : "사진 크게 보기"}
          onPress={() => onOpen(at)}
          // 아주 길거나 넓은 한 장은 가운데만 보인다. 받기 전에도 자리가 있어서 글이 밀리지 않는다.
          style={{ aspectRatio: count > 1 ? 1 : Math.min(1.8, Math.max(0.75, width / height)) }}
          className={(state) =>
            `${cls("pressable", { size: "wide" })} ${cls("chat__photo", {}, state)}`
          }
        >
          <img src={src} alt="" loading="lazy" className="chat__image" />
        </Press>
      ))}
    </div>
  );
}
