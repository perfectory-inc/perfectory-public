"use client";

import { type ReactNode, useLayoutEffect, useRef } from "react";

const SHORTEST = 32;
const PRESSABLE =
  "a[href], button:not(:disabled), input:not(:disabled), textarea:not(:disabled), [tabindex='0']";

/** 위아래로 움직이는 자리. 막대는 내용 위에 얹혀서 폭을 줄이지 않는다. 움직이는 것은 브라우저가 한다. */
export function Scroll({
  onScrolled,
  children,
}: {
  /** 맨 위를 떠났는지. */
  onScrolled?: (scrolled: boolean) => void;
  children: ReactNode;
}) {
  const box = useRef<HTMLDivElement>(null);
  const content = useRef<HTMLDivElement>(null);
  const thumb = useRef<HTMLDivElement>(null);
  const grab = useRef<{ y: number; top: number }>(null);

  const measure = () => {
    const { clientHeight: seen = 0, scrollHeight: all = 0, scrollTop: top = 0 } = box.current ?? {};
    const length = Math.max(SHORTEST, (seen * seen) / Math.max(all, 1));
    return { top, rest: all - seen, length, road: seen - length };
  };
  const draw = () => {
    if (!thumb.current) return;
    const { top, rest, length, road } = measure();
    // 글만 긴 판도 글자판으로 굴린다. 누를 것이 있으면 그리로 옮겨 가며 구른다.
    if (rest >= 1 && !content.current?.querySelector(PRESSABLE))
      box.current?.setAttribute("tabindex", "0");
    else box.current?.removeAttribute("tabindex");
    thumb.current.hidden = rest < 1;
    thumb.current.style.height = `${length}px`;
    thumb.current.style.transform = `translateY(${rest < 1 ? 0 : (top / rest) * road}px)`;
  };
  // biome-ignore lint/correctness/useExhaustiveDependencies: 재는 것은 늘 지금의 크기를 읽는다.
  useLayoutEffect(() => {
    draw();
    const watch = new ResizeObserver(draw);
    for (const part of [box.current, content.current]) if (part) watch.observe(part);
    return () => watch.disconnect();
  }, []);

  return (
    <div className="scroll">
      <div
        ref={box}
        className="scroll__box"
        onScroll={(event) => {
          if (event.target !== event.currentTarget) return;
          draw();
          onScrolled?.(event.currentTarget.scrollTop > 0);
        }}
      >
        <div ref={content} className="scroll__content">
          {children}
        </div>
      </div>
      <div
        ref={thumb}
        className="scroll__thumb"
        aria-hidden="true"
        hidden
        onPointerDown={(event) => {
          event.preventDefault();
          event.currentTarget.setPointerCapture(event.pointerId);
          grab.current = { y: event.clientY, top: measure().top };
        }}
        onPointerMove={(event) => {
          if (!grab.current || !box.current) return;
          const { rest, road } = measure();
          box.current.scrollTop =
            grab.current.top + ((event.clientY - grab.current.y) / Math.max(road, 1)) * rest;
        }}
        onLostPointerCapture={() => {
          grab.current = null;
        }}
      />
    </div>
  );
}
