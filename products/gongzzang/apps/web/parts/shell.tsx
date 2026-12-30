import { type ReactNode, useRef } from "react";

/** 앱의 틀: 머리(이름, 찾기, 내 자리)와 메뉴, 그 안의 화면. 휴대폰에서는 아래 메뉴가 대신해요. */
export function Shell({
  name,
  skip,
  brand,
  search,
  searchOnPhone,
  account,
  nav,
  tabs,
  tabsOnPhone,
  children,
}: {
  /** 화면 읽기에 들리는 이름. 화면의 제목들은 이 아래에 있어요. */
  name: string;
  /** 자판으로 처음 닿는 단추. 메뉴를 다 지나지 않고 화면으로 가요. */
  skip: string;
  brand: ReactNode;
  search: ReactNode;
  /** 휴대폰에서도 위에 찾는 칸을 두는 화면인가: 지도. */
  searchOnPhone: boolean;
  account: ReactNode;
  nav: ReactNode;
  tabs: ReactNode;
  /** 휴대폰의 아래 메뉴를 보일 화면인가: 메뉴가 바로 여는 첫 화면이고, 덮은 판이 없을 때. */
  tabsOnPhone: boolean;
  children: ReactNode;
}): React.ReactElement {
  const page = useRef<HTMLDivElement>(null);
  const toPage = () => {
    const to = page.current?.querySelector("h2") ?? page.current;
    to?.setAttribute("tabindex", "-1");
    to?.focus();
  };
  return (
    <div className="shell">
      <button type="button" className="shell__skip" onClick={toPage}>
        {skip}
      </button>
      <header className={searchOnPhone && search ? "shell__bar shell__bar--search" : "shell__bar"}>
        <h1 className="shell__name">{name}</h1>
        <div className="shell__brand">{brand}</div>
        <div className="shell__search">{search}</div>
        <div className="shell__account">{account}</div>
      </header>
      <div className="shell__nav">{nav}</div>
      <div ref={page} className="shell__page">
        {children}
      </div>
      <div className={tabsOnPhone ? "shell__tabs" : "shell__tabs shell__tabs--away"}>{tabs}</div>
    </div>
  );
}

/** 화면 맨 위에 떠서 늘 보이는 한마디. */
export const TopNote = ({ children }: { children: ReactNode }): React.ReactElement => (
  <p className="top-note" role="status">
    {children}
  </p>
);
