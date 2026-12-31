"use client";

import { usePresence } from "motion/react";
import { BottomSheet as Base, type BottomSheetElement } from "pure-web-bottom-sheet/react";
import {
  type CSSProperties,
  type ReactNode,
  useEffect,
  useEffectEvent,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { Button } from "react-aria-components/Button";
import { Sheet, SheetBackdrop, SheetContent, SheetOverlay } from "react-aria-components/Sheet";
import { cls } from "../cls";
import { useBack } from "./escape";
import { watchKeyboard } from "./keyboard";
import { Window } from "./Window";

type WindowShape = {
  open: boolean;
  onClose: () => void;
  title: string;
  children: ReactNode;
  /** 아래에 늘 붙어 있는 단추들. */
  footer?: ReactNode;
  stops?: never;
};

type StopsShape = {
  /** `Panel` 처럼 `AnimatePresence` 안에서는 주지 않는다. */
  open?: boolean;
  /** 끝까지 내리면 부른다. 없으면 가장 낮은 자리 밑으로 내려가지 않는다. */
  onClose?: () => void;
  /** `Panel` 하나. */
  children: ReactNode;
  /** 멈추는 높이, 낮은 것부터. 수는 px, `%` 는 다 올린 높이의 몫. 다 올린 자리는 늘 있어서 적지 않는다. */
  stops: (number | `${number}%`)[];
  /** 지금 멈춘 자리. 0 이 가장 낮고 `stops.length` 가 다 올린 것이다. */
  at: number;
  /** 끌거나 단추를 눌러 다른 자리에 멈췄다. 안의 글칸을 누르면 다 올라온다. */
  onStop: (at: number) => void;
  /** 다 올렸을 때 위에 남기는 자리(px). */
  room?: number;
  /** 아래 메뉴(`TabBar`)가 있는 화면이다. 그 위에 선다. */
  onTabBar?: boolean;
};

export type BottomSheetProps = WindowShape | StopsShape;

/**
 * 아래에서 올라오는 판. `stops` 가 없으면 화면을 막고 하나를 묻는 창이고, 있으면 몇 자리에 멈추며 뒤의 지도를 막지 않는다.
 * 넓은 화면에서는 `Dialog` 나 `Popover`, `Panel` 을 쓴다.
 */
export function BottomSheet(props: BottomSheetProps) {
  if (props.stops) return <Stops {...props} />;
  const { open, onClose, ...window } = props;
  return <SheetWindow {...window} state={{ isOpen: open, onOpenChange: () => onClose() }} />;
}

/** 화면을 막는 모습. `state` 가 없으면 둘러싼 `DialogTrigger` 가 열고 닫는다. */
export function SheetWindow({
  title,
  children,
  footer,
  state = {},
}: {
  title: string;
  children: ReactNode;
  footer?: ReactNode | ((close: () => void) => ReactNode);
  state?: { isOpen?: boolean; onOpenChange?: (open: boolean) => void };
}) {
  return (
    <SheetOverlay {...state} className="sheet-window-layer">
      <SheetBackdrop className="sheet-window-scrim" swipeAnimation="sheet-window-dim" />
      <Sheet className="sheet-window" overscrollPadding>
        <SheetContent className="sheet-window__in">
          {({ close }) => (
            <>
              <Back close={close} />
              <Window
                title={title}
                onClose={close}
                footer={typeof footer === "function" ? footer(close) : footer}
              >
                {children}
              </Window>
            </>
          )}
        </SheetContent>
      </Sheet>
    </SheetOverlay>
  );
}

function Back({ close }: { close: () => void }) {
  useBack(true, close);
  return null;
}

/** 서버가 그린 판은 코드가 오기 전에도 제 높이에 서 있다(`web/phone.css`). */
const DRAWN = typeof window === "undefined" ? { "data-drawn": "" } : {};

const heightOf = (stop: StopsShape["stops"][number]) =>
  typeof stop === "number" ? `${stop}px` : stop;

const TYPED = "textarea, input:not([type=radio], [type=checkbox], [type=file], [type=range])";

function Stops({
  open: wanted = true,
  onClose,
  children,
  stops,
  at,
  onStop,
  room = 12,
  onTabBar,
}: StopsShape) {
  const sheet = useRef<BottomSheetElement>(null);
  const [first] = useState(at);
  const [here, gone] = usePresence();
  const open = wanted && here;
  /** 브라우저가 멈췄다고 알린 자리. 아직 한 번도 서지 않았으면 없다. */
  const stood = useRef<number>(undefined);
  const top = stops.length;

  useEffect(watchKeyboard, []);
  useEffect(() => {
    if (here) return;
    let back = false;
    // 판은 웹 컴포넌트 안에서 움직인다. 그 끝은 밖으로 알려지지 않는다.
    const moves = sheet.current?.shadowRoot?.getAnimations() ?? [];
    const slides = moves.filter((move) => move instanceof CSSTransition);
    Promise.allSettled(slides.map((slide) => slide.finished)).then(() => {
      if (!back) gone();
    });
    return () => {
      back = true;
    };
  }, [here, gone]);
  useEffect(() => {
    if (!open || stood.current === undefined || stood.current === at) return;
    const still = matchMedia("(prefers-reduced-motion: reduce)").matches;
    sheet.current?.snapToPoint(at + 1, { behavior: still ? "instant" : "smooth" });
  }, [open, at]);

  const settled = useEffectEvent((next: number) => {
    const before = stood.current;
    // 처음 서기 전에는 맨 아래에 있다. 내린 것이 아니다.
    if (next < 0 && before === undefined) return;
    stood.current = next;
    if (!open) return;
    if (next < 0) onClose?.();
    else if (next !== at) onStop(next);
  });
  // 서버가 그린 웹 컴포넌트를 이어받을 때 React 는 `on…` 으로 준 알림을 듣지 않는다.
  useLayoutEffect(() => {
    const drawn = sheet.current;
    const tell = (event: Event) =>
      settled((event as CustomEvent<{ snapIndex: number }>).detail.snapIndex - 1);
    drawn?.addEventListener("snap-position-change", tell);
    return () => drawn?.removeEventListener("snap-position-change", tell);
  }, []);

  return (
    <Base
      ref={sheet}
      nested-scroll
      {...(onClose ? { "swipe-to-dismiss": true } : {})}
      className={cls("bottom-sheet", { closed: !open, low: at < top, "tab-bar": onTabBar })}
      {...DRAWN}
      style={
        {
          "--room": `${room}px`,
          // 굴린 만큼 커지는 CSS 가 없는 브라우저가 코드를 기다리는 동안의 높이. 그 뒤로는 코드가 적는다.
          "--sheet-position": heightOf(stops[first] ?? "100%"),
        } as CSSProperties
      }
      inert={!open}
      onFocusCapture={({ target }) => {
        if (target.matches(TYPED) && at < top) onStop(top);
      }}
    >
      {["100%" as const, ...stops.toReversed()].map((stop, index) => (
        <div
          key={stop}
          slot="snap"
          className={`${index === 0 ? "top" : ""} ${top - index === first ? "initial" : ""}`}
          style={{ "--snap": heightOf(stop) } as CSSProperties}
        />
      ))}
      <div slot="header" className="bottom-sheet__head">
        <Button
          aria-label={at < top ? "판 올리기" : "판 내리기"}
          onPress={() => onStop(at < top ? at + 1 : 0)}
          className={(state) => cls("bottom-sheet__grip", {}, state)}
        />
      </div>
      <div className="bottom-sheet__in">{children}</div>
    </Base>
  );
}
