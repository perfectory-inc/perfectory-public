"use client";

import type { RefObject } from "react";

export type SkipToPageProps = {
  /** 메뉴 다음의 화면. */
  page: RefObject<HTMLElement | null>;
};

/** 틀의 맨 앞에 두는 단추. 자판으로 닿았을 때만 보이고, 메뉴를 다 지나지 않고 화면의 첫 제목으로 간다. */
export function SkipToPage({ page }: SkipToPageProps) {
  const skip = () => {
    const to = page.current?.querySelector<HTMLElement>("h1, h2") ?? page.current;
    if (!to) return;
    to.tabIndex = -1;
    to.focus();
  };
  return (
    <button type="button" className="skip-to-page" onClick={skip}>
      메뉴 건너뛰기
    </button>
  );
}
