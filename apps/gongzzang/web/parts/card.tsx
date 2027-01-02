"use client";

import { type ReactNode, useEffect, useEffectEvent, useRef } from "react";

/** 짧은 사실 여럿을 가는 선으로 나눠요. 없는 것은 자리도 없어요. */
export function Split({
  items,
}: {
  items: readonly (string | false | null | undefined)[];
}): React.ReactElement {
  return (
    <span className="split">
      {items
        .filter((item) => typeof item === "string" && item !== "")
        .map((item) => (
          <span key={String(item)} className="split__one">
            {item}
          </span>
        ))}
    </span>
  );
}

/** 사진이 없는 카드에서 글 옆에 두는 빈 자리: 떠 있는 하트 밑으로 긴 주소가 들어가지 않아요. */
export function HeartRoom(): React.ReactElement {
  return <div className="heart-room" />;
}

/** 굴려서 여기까지 오면 알려요: 목록의 다음 쪽. */
export function Seen({
  onSeen,
  children,
}: {
  onSeen: () => void;
  children: ReactNode;
}): React.ReactElement {
  const here = useRef<HTMLDivElement>(null);
  const seen = useEffectEvent(onSeen);
  useEffect(() => {
    if (!here.current) return;
    const watch = new IntersectionObserver(([entry]) => entry?.isIntersecting && seen());
    watch.observe(here.current);
    return () => watch.disconnect();
  }, []);
  return <div ref={here}>{children}</div>;
}
