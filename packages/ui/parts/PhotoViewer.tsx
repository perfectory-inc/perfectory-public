"use client";

import { type ReactNode, useEffect, useRef, useState } from "react";
import { IconButton } from "./IconButton";

export type PhotoViewerProps = {
  /** 무엇의 사진인지. */
  label: string;
  /** `show` 는 그 사진을 그린다. `opened` 는 그 차례가 한 번이라도 왔는지다: 큰 그림은 그때 부른다. */
  photos: { title?: string | null | undefined; show: (opened: boolean) => ReactNode }[];
  /** 몇 번째부터. 처음이 0 이다. */
  at: number;
  onClose: () => void;
};

/** 화면을 다 쓰는 사진. 휴대폰은 옆으로 밀고, PC 는 화살표 단추나 방향키로 넘긴다. */
export function PhotoViewer({ label, photos, at, onClose }: PhotoViewerProps) {
  const box = useRef<HTMLDialogElement>(null);
  const row = useRef<HTMLDivElement>(null);
  const [now, setNow] = useState(at);
  const [opened, setOpened] = useState<readonly number[]>([at]);
  const go = (to: number, behavior: ScrollBehavior = "auto") =>
    row.current?.scrollTo({ left: to * row.current.clientWidth, behavior });
  // biome-ignore lint/correctness/useExhaustiveDependencies: 열릴 때 한 번, 고른 사진으로.
  useEffect(() => {
    box.current?.showModal();
    go(at, "instant");
  }, []);
  const seen = (number: number) => {
    setNow(number);
    setOpened((had) => (had.includes(number) ? had : [...had, number]));
  };
  const onKeyDown = (event: React.KeyboardEvent) => {
    const by = { ArrowLeft: -1, ArrowRight: 1 }[event.key];
    if (by) {
      event.preventDefault();
      go(Math.min(photos.length - 1, Math.max(0, now + by)));
    } else if (event.key === "Escape") {
      // 뒤의 판까지 닫히지 않게 여기서 끝낸다.
      event.preventDefault();
      onClose();
    }
  };
  const title = photos[now]?.title;
  return (
    <dialog
      ref={box}
      aria-label={label}
      className="viewer"
      onKeyDown={onKeyDown}
      onClose={onClose}
      onCancel={onClose}
    >
      <header className="viewer__head">
        <span aria-live="polite">
          {now + 1} / {photos.length}
          {title ? <span className="viewer__title">{title}</span> : null}
        </span>
        <IconButton icon="close" label="닫기" onPress={onClose} />
      </header>
      <div className="viewer__body">
        <div
          ref={row}
          className="viewer__row"
          onScroll={({ currentTarget: { scrollLeft, clientWidth } }) =>
            clientWidth && seen(Math.round(scrollLeft / clientWidth))
          }
        >
          {photos.map((photo, order) => (
            // biome-ignore lint/suspicious/noArrayIndexKey: 같은 사진이 두 번 올 수 있다. 순서가 그 사진이다.
            <div key={order} className="viewer__one">
              {photo.show(opened.includes(order))}
            </div>
          ))}
        </div>
        {now > 0 ? (
          <div className="viewer__go">
            <IconButton
              icon="back"
              label="앞 사진"
              size="l"
              variant="float"
              onPress={() => go(now - 1)}
            />
          </div>
        ) : null}
        {now < photos.length - 1 ? (
          <div className="viewer__go viewer__go--next">
            <IconButton
              icon="right"
              label="다음 사진"
              size="l"
              variant="float"
              onPress={() => go(now + 1)}
            />
          </div>
        ) : null}
      </div>
    </dialog>
  );
}
