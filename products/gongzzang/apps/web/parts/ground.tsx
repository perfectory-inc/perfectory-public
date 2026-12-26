import { Icon } from "@perfectory/ui";
import type { ReactNode, RefObject } from "react";

/** 지도가 놓이는 바닥과 그 위의 것들. `left` 는 판이 가린 왼쪽의 폭이라, 위의 것들은 그 옆에 서요. */
export function Ground({
  map,
  left,
  children,
}: {
  map: RefObject<HTMLDivElement | null>;
  left: number;
  children: ReactNode;
}): React.ReactElement {
  return (
    <div className="ground" style={{ "--covered": `${left}px` } as React.CSSProperties}>
      <div ref={map} className="ground__map" />
      {children}
    </div>
  );
}

/** 지도를 못 그렸을 때, 보이는 자리의 가운데에서 말해요. */
export function OnGround({ children }: { children: ReactNode }): React.ReactElement {
  return <div className="ground__middle">{children}</div>;
}

/** 지도를 가리지 않게 칩 줄 아래에서 말해요. */
export function UnderChips({ children }: { children: ReactNode }): React.ReactElement {
  return <div className="ground__under-chips">{children}</div>;
}

/** 지도 위의 칩 한 줄. 남은 자리가 좁으면 숨고, 휴대폰에서는 옆으로 밀어요. */
export function ChipRow({
  label,
  children,
}: {
  label: string;
  children: ReactNode;
}): React.ReactElement {
  return (
    <div className="ground__chips">
      {/* biome-ignore lint/a11y/useSemanticElements: fieldset 은 적는 칸의 묶음이다. */}
      <div role="group" aria-label={label} className="ground__chip-row">
        {children}
      </div>
    </div>
  );
}

/** 지도에 겹쳐 본 것들. 칩의 줄 아래에 서요. */
export function OnRow({
  label,
  children,
}: {
  label: string;
  children: ReactNode;
}): React.ReactElement {
  return (
    // biome-ignore lint/a11y/useSemanticElements: fieldset 은 적는 칸의 묶음이다.
    <div role="group" aria-label={label} className="ground__on">
      {children}
    </div>
  );
}

/** 겹쳐 본 것 하나의 이름. 누르면 꺼요. */
export function OnChip({
  label,
  onPress,
  mark,
  children,
}: {
  label: string;
  onPress: () => void;
  /** 지도에서 어떻게 생겼는지. */
  mark: ReactNode;
  children: ReactNode;
}): React.ReactElement {
  return (
    <button type="button" aria-label={label} className="on-chip" onClick={onPress}>
      {mark}
      {children}
      <Icon name="close" size={16} />
    </button>
  );
}

/** 늦게 오는 글의 자리. 가장 길 때(`most`)만큼 처음부터 비워 두어, 글이 와도 곁의 단추가 움직이지 않아요. */
export function Held({
  most,
  children,
}: {
  most: ReactNode;
  children: ReactNode;
}): React.ReactElement {
  return (
    <div className="held">
      <div className="held__most" aria-hidden="true">
        {most}
      </div>
      <div>{children}</div>
    </div>
  );
}

/** 지도 오른쪽의 단추들. */
export function Tools({
  at,
  children,
}: {
  at: "top" | "bottom";
  children: ReactNode;
}): React.ReactElement {
  return <div className={`ground__tools ground__tools--${at}`}>{children}</div>;
}

/** PC 에만 있는 단추. 손가락으로는 두 손가락이 대신해요. */
export function WideOnly({ children }: { children: ReactNode }): React.ReactElement {
  return <div className="ground__wide">{children}</div>;
}

/** 목록을 닫았을 때 지도 아래에서 여기 몇 개인지 말하고, 누르면 목록이 열려요. */
export function CountPill({
  label,
  counts,
  onPress,
}: {
  label: string;
  counts: readonly { readonly name: string; readonly count: string }[];
  onPress: () => void;
}): React.ReactElement {
  return (
    <button type="button" className="count-pill" onClick={onPress}>
      <span className="count-pill__label">{label}</span>
      {counts.map(({ name, count }) => (
        <span key={name} className="count-pill__one">
          {name} <em className="count-pill__count">{count}</em>
        </span>
      ))}
    </button>
  );
}

/** 지도에 칠한 색 하나. 색은 지도의 것이에요(`lib/map/colors.ts`). 색이 없으면 실거래 값의 네모예요. */
export function Swatch({ color }: { color?: string }): React.ReactElement {
  if (!color) return <span aria-hidden="true" className="swatch swatch--deal" />;
  return <span aria-hidden="true" className="swatch" style={{ backgroundColor: color }} />;
}
