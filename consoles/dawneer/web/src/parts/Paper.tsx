import { type KeyboardEvent, type PointerEvent, useState } from "react";
import type { FieldRead, PageRegion } from "@perfectory/platform/member";
import { AIM, dragged, moved, type Point } from "../lib/paperBox";
import "./paper.css";

/** 쪽 위의 자리. */
const placed = (box: Omit<PageRegion, "page">) => ({
  left: `${box.left * 100}%`,
  top: `${box.top * 100}%`,
  width: `${box.width * 100}%`,
  height: `${box.height * 100}%`,
});

/** 화살표로 옮기는 상자가 화면 밖으로 가면 따라간다. */
const follow = (box: HTMLElement | null) => box?.scrollIntoView({ block: "nearest" });

const unsure = (part: string, field: FieldRead) => (field.unsure ? `${part} ${part}--unsure` : part);

/** 그림의 상자와 읽은 값의 줄을 잇는 번호. */
export function FieldNumber({ field, number }: { field: FieldRead; number: number }) {
  return <span className={unsure("paper__number", field)}>{number}</span>;
}

/** 그 칸보다 앞에서 바로 그 자리를 읽은 칸의 수. */
const sharing = (fields: FieldRead[], at: number) => {
  const place = JSON.stringify(fields[at]?.region);
  return fields.slice(0, at).filter((field) => JSON.stringify(field.region) === place).length;
};

/** 매물의 사진 한 장. 누르면 올린 파일 그대로가 새 창에서 열린다. */
export function ListingPhoto({ src, file, name }: { src: string; file: string; name: string }) {
  return (
    <a href={file} target="_blank" rel="noreferrer" className="paper">
      <img src={src} alt={name} className="paper__page" />
    </a>
  );
}

/** 서류 한 쪽. 누르면 새 창에서 크게 열린다. 읽은 칸마다 번호 붙은 상자가 있다. */
export function Paper({ url, name, page, fields }: { url: string; name: string; page: number; fields: FieldRead[] }) {
  return (
    <a href={url} target="_blank" rel="noreferrer" className="paper">
      <img src={url} alt={name} className="paper__page" />
      {fields.map(
        (field, at) =>
          field.region?.page === page && (
            <span key={at} aria-hidden="true" className={unsure("paper__box", field)} style={placed(field.region)}>
              {/* 한 자리에서 두 칸을 읽으면(법인 소유자와 그 번호) 번호를 나란히 놓는다. */}
              <span className={unsure("paper__number", field)} style={{ right: `calc(100% + ${2 + sharing(fields, at) * 20}px)` }}>
                {at + 1}
              </span>
            </span>
          ),
      )}
    </a>
  );
}

/** 가릴 상자를 끌어서 그리거나, 화살표로 옮기고(Shift 와 함께면 크기) Enter 로 놓는 한 쪽. */
export function PaperToMask({
  url,
  name,
  page,
  boxes,
  onDraw,
}: {
  url: string;
  name: string;
  page: number;
  boxes: PageRegion[];
  onDraw: (box: PageRegion) => void;
}) {
  const [drag, setDrag] = useState<{ from: Point; to: Point } | null>(null);
  const [aim, setAim] = useState<typeof AIM | null>(null);
  const at = (event: PointerEvent<HTMLDivElement>): Point => {
    const frame = event.currentTarget.getBoundingClientRect();
    return { x: (event.clientX - frame.left) / frame.width, y: (event.clientY - frame.top) / frame.height };
  };
  const press = (event: KeyboardEvent) => {
    if (!aim) return;
    const next = moved(aim, event.key, event.shiftKey);
    if (!next && event.key !== "Enter") return;
    event.preventDefault();
    if (next) setAim(next);
    else onDraw({ page, ...aim });
  };
  const drawing = drag && dragged(page, drag.from, drag.to);
  return (
    <div
      className="paper paper--drawing"
      role="application"
      aria-label={`${name}에서 가릴 곳`}
      // biome-ignore lint/a11y/noNoninteractiveTabindex: 자판으로 상자를 놓는 자리다.
      tabIndex={0}
      onFocus={(event) => event.currentTarget.matches(":focus-visible") && setAim(AIM)}
      onBlur={() => setAim(null)}
      onKeyDown={press}
      onPointerDown={(event) => {
        event.currentTarget.setPointerCapture(event.pointerId);
        setDrag({ from: at(event), to: at(event) });
      }}
      onPointerMove={(event) => drag && setDrag({ ...drag, to: at(event) })}
      onPointerUp={() => {
        if (drawing) onDraw(drawing);
        setDrag(null);
      }}
      onPointerCancel={() => setDrag(null)}
    >
      <img src={url} alt={name} draggable={false} className="paper__page" />
      {[...boxes, ...(drawing ? [drawing] : [])].map((box, index) => (
        <span key={index} aria-hidden="true" className="paper__ink" style={placed(box)} />
      ))}
      {aim && <span key={JSON.stringify(aim)} ref={follow} aria-hidden="true" className="paper__aim" style={placed(aim)} />}
    </div>
  );
}
