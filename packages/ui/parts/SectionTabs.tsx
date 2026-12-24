"use client";

import { useEffect, useRef, useState } from "react";
import { Button } from "react-aria-components/Button";
import {
  SharedElement,
  SharedElementTransition,
} from "react-aria-components/SharedElementTransition";
import { cls } from "../cls";

export type SectionTabsProps = {
  label: string;
  /** 같은 판 안의 `PanelSection` 의 `id` 와 짧은 이름. */
  items: { id: string; label: string }[];
};

/** 긴 판의 묶음으로 바로 내려간다. 위에 붙어 있고, 판을 움직이면 지금 보는 묶음을 따라간다. */
export function SectionTabs({ label, items }: SectionTabsProps) {
  const bar = useRef<HTMLElement>(null);
  /** 눌러서 가는 동안과, 그 묶음이 맨 위까지 못 올라올 때는 누른 것이 켜져 있는다. */
  const going = useRef(false);
  const [at, setAt] = useState(items[0]?.id);
  const ids = items.map(({ id }) => id).join(" ");

  useEffect(() => {
    const box = bar.current?.closest(".scroll__box");
    const area = box?.parentElement;
    if (!box || !area) return;
    const follow = () => {
      if (going.current) return;
      const edge = (bar.current?.getBoundingClientRect().bottom ?? 0) + 8;
      const passed = ids.split(" ").filter((id) => {
        const part = document.getElementById(id);
        return part && part.getBoundingClientRect().top <= edge;
      });
      setAt(passed.at(-1) ?? ids.split(" ")[0]);
    };
    const byHand = () => {
      going.current = false;
    };
    const hands = ["wheel", "touchmove", "pointerdown", "keydown"] as const;
    box.addEventListener("scroll", follow, { passive: true });
    for (const hand of hands) area.addEventListener(hand, byHand, { passive: true, capture: true });
    return () => {
      box.removeEventListener("scroll", follow);
      for (const hand of hands) area.removeEventListener(hand, byHand, { capture: true });
    };
  }, [ids]);

  const go = (id: string) => {
    going.current = true;
    setAt(id);
    const still = matchMedia("(prefers-reduced-motion: reduce)").matches;
    document
      .getElementById(id)
      ?.scrollIntoView({ block: "start", behavior: still ? "auto" : "smooth" });
  };
  return (
    <nav ref={bar} aria-label={label} className={cls("tabs__list", { sticky: true })}>
      <SharedElementTransition>
        {items.map((item) => (
          <Button
            key={item.id}
            {...(item.id === at ? { "aria-current": "location" as const } : {})}
            onPress={() => go(item.id)}
            className={(state) =>
              `${cls("pressable", { size: "wide" })} ${cls("tabs__tab", {}, { ...state, isSelected: item.id === at })}`
            }
          >
            {item.label}
            <SharedElement name="bar" isVisible={item.id === at} className="tabs__bar" />
          </Button>
        ))}
      </SharedElementTransition>
    </nav>
  );
}
