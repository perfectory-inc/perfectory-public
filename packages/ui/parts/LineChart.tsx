"use client";

import type { PointerEvent } from "react";
import { useState } from "react";
import { cls } from "../cls";

export type LinePoint = {
  /** 가로축의 자리: 해. */
  at: number;
  value: number;
};
/** 무엇인지 적는 이름과 그 값들. */
type Named<One> = { name: string; of: readonly One[] };
export type LineChartProps = {
  /** 무엇의 그래프인지. 화면 읽는 기기가 읽는다. */
  label: string;
  /** 가로축의 처음과 끝. */
  from: number;
  to: number;
  /** 읽을 선. 자리가 이어지지 않으면 선도 끊기고, 홀로 남은 값은 점이 된다. */
  line: Named<LinePoint>;
  /** 견주어 볼 옅은 점선. */
  beside?: Named<LinePoint> | undefined;
  /** 선에 들지 않는 값 하나하나. 자리는 해의 사이일 수 있다. */
  dots?: Named<{ at: number; value: number }> | undefined;
  /** 같은 가로축 아래의 막대: 거래 수. 선에 값이 없는 자리도 고를 수 있다. */
  bars?: Named<{ at: number; value: number }> | undefined;
  /** 지금 보고 있는 자리나 점. */
  picked: ChartPick | undefined;
  onPick: (picked: ChartPick | undefined) => void;
  /** 그 자리의 값을 읽는 말. */
  say: (at: number) => string;
  /** 눈금의 글: `1,000만`. */
  tick: (value: number) => string;
};
export type ChartPick = { at: number } | { dot: number };
type Picks = Record<
  "onPointerDown" | "onPointerMove" | "onPointerLeave",
  (event: PointerEvent<HTMLDivElement>) => void
>;

/** 점은 손끝이 이만큼(px) 가까울 때 고른다. */
const REACH = 14;
/** 가로축에 적는 글은 이보다 많지 않다. */
const NAMES = 6;

/** 바탕의 줄 둘까지: 1, 2, 2.5, 5 로 떨어지는 값. */
function ticksOf(most: number): number[] {
  const unit = 10 ** Math.floor(Math.log10(most / 2));
  const step = [5, 2.5, 2, 1].map((by) => by * unit).find((by) => by <= most / 2) ?? unit;
  return [1, 2, 3].map((by) => by * step).filter((value) => value <= most);
}

/** 글이 겹치지 않게 고른 자리. 끝은 늘 있다. */
function namedOf(from: number, to: number): number[] {
  const span = to - from + 1;
  const every = [1, 2, 5, 10, 20].find((by) => span / by <= NAMES) ?? 50;
  const all = Array.from({ length: span }, (_, order) => from + order);
  return all.filter((at) => at === to || (at % every === 0 && (to - at) * NAMES >= span));
}

const valuesOf = (named: Named<LinePoint> | undefined) => named?.of ?? [];

/** 이어진 자리끼리 묶는다. */
function runsOf(points: readonly LinePoint[]): LinePoint[][] {
  const runs: LinePoint[][] = [];
  for (const point of points) {
    const run = runs.at(-1);
    if (run?.at(-1)?.at === point.at - 1) run.push(point);
    else runs.push([point]);
  }
  return runs;
}

/** 해마다의 값을 잇는 선. 값 없이 막대만 있으면 막대만 그린다. 마우스나 손가락을 옮기거나 화살표 키를 누르면 한 자리씩 본다. */
export function LineChart({
  label,
  from,
  to,
  line: read,
  beside: compared,
  dots: single,
  bars,
  picked,
  onPick,
  say,
  tick,
}: LineChartProps) {
  const [focused, setFocused] = useState(false);
  const [line, beside, dots] = [valuesOf(read), valuesOf(compared), valuesOf(single)];
  const stops = [...new Set([...line, ...beside, ...valuesOf(bars)].map(({ at }) => at))].sort(
    (a, b) => a - b,
  );
  const most = Math.max(0, ...[...line, ...beside, ...dots].map(({ value }) => value));
  const last = line.at(-1)?.at ?? stops.at(-1);
  if (last === undefined) return null;

  const x = (at: number) => ((at - from + 0.5) / (to - from + 1)) * 100;
  const y = (value: number) => (value / (most * 1.08)) * 100;
  const path = (points: LinePoint[]) =>
    points.map(({ at, value }, order) => `${order ? "L" : "M"}${x(at)} ${100 - y(value)}`).join("");
  const at = picked && "at" in picked ? picked.at : undefined;
  const seen = picked && "dot" in picked ? undefined : (at ?? last);
  const seenPoint = line.find((point) => point.at === seen);

  const point = (event: PointerEvent<HTMLDivElement>) => {
    const { left, top, width, height } = event.currentTarget.getBoundingClientRect();
    const [toX, toY] = [event.clientX - left, event.clientY - top];
    const far = (dot: { at: number; value: number }) =>
      Math.hypot((x(dot.at) / 100) * width - toX, (1 - y(dot.value) / 100) * height - toY);
    const near = dots.reduce(
      (best, dot, order) => (far(dot) < (dots[best] ? far(dots[best]) : REACH) ? order : best),
      -1,
    );
    if (near >= 0) return onPick({ dot: near });
    const wanted = (toX / width) * 100;
    const away = (stop: number) => Math.abs(x(stop) - wanted);
    onPick({ at: stops.reduce((best, stop) => (away(stop) < away(best) ? stop : best), last) });
  };

  const picks: Picks = {
    onPointerDown: point,
    onPointerMove: point,
    onPointerLeave: ({ pointerType }) => pointerType === "mouse" && onPick(undefined),
  };

  return (
    <div className={cls("line-chart", {}, { isFocusVisible: focused })}>
      {most > 0 && (
        <div className="line-chart__plot" {...picks}>
          {ticksOf(most).map((value) => (
            <span key={value} className="line-chart__tick" style={{ bottom: `${y(value)}%` }}>
              <span className="line-chart__tick-name">{tick(value)}</span>
            </span>
          ))}
          <svg
            className="line-chart__lines"
            viewBox="0 0 100 100"
            preserveAspectRatio="none"
            fill="none"
            stroke="currentColor"
            strokeLinecap="round"
            strokeLinejoin="round"
            aria-hidden
          >
            {runsOf(beside).map((run) => (
              <path
                key={run[0]?.at}
                className="line-chart__beside"
                d={path(run)}
                strokeWidth={1.5}
                strokeDasharray="4 4"
                vectorEffect="non-scaling-stroke"
              />
            ))}
            {runsOf(line).map((run) => (
              <path
                key={run[0]?.at}
                className="line-chart__line"
                // 앞뒤가 빈 해는 이을 것이 없어 점 하나로 보인다.
                d={path(run.length > 1 ? run : [...run, ...run])}
                strokeWidth={2.5}
                vectorEffect="non-scaling-stroke"
              />
            ))}
          </svg>
          {seen !== undefined && (
            <span className="line-chart__cursor" style={{ left: `${x(seen)}%` }} />
          )}
          {dots.map((dot, order) => (
            <span
              // biome-ignore lint/suspicious/noArrayIndexKey: 고른 점을 차례로 말한다.
              key={order}
              className={cls("line-chart__dot", {
                picked: picked !== undefined && "dot" in picked && picked.dot === order,
              })}
              style={{ left: `${x(dot.at)}%`, bottom: `${y(dot.value)}%` }}
            />
          ))}
          {seenPoint && (
            <span
              className="line-chart__here"
              style={{ left: `${x(seenPoint.at)}%`, bottom: `${y(seenPoint.value)}%` }}
            />
          )}
        </div>
      )}
      {bars && (
        <Bars
          {...bars}
          seen={seen}
          x={x}
          width={60 / (to - from + 1)}
          picks={most > 0 ? undefined : picks}
        />
      )}
      <div className="line-chart__names">
        {namedOf(from, to).map((name) => (
          <span
            key={name}
            className={cls("line-chart__name", { last: name === to })}
            // 끝의 글은 막대의 한가운데에 놓되 그래프 밖으로 나가지 않는다. 1.15em 은 네 자리 숫자의 반이다.
            style={
              name === to
                ? { right: `max(0px, calc(${100 - x(name)}% - 1.15em))` }
                : { left: `${x(name)}%` }
            }
          >
            {name}
          </span>
        ))}
      </div>
      <Legend line={read} dot={single} beside={compared} />
      <input
        type="range"
        className="visually-hidden"
        aria-label={label}
        aria-valuetext={say(at ?? last)}
        min={0}
        max={stops.length - 1}
        value={stops.indexOf(at ?? last)}
        onChange={(event) => onPick({ at: stops[event.currentTarget.valueAsNumber] ?? last })}
        onFocus={(event) => setFocused(event.currentTarget.matches(":focus-visible"))}
        onBlur={() => {
          setFocused(false);
          onPick(undefined);
        }}
      />
    </div>
  );
}

/** 선이 무엇인지. 그릴 것이 하나뿐이면 그래프의 제목이 이미 말한다. */
function Legend(names: Record<"line" | "dot" | "beside", Named<unknown> | undefined>) {
  const drawn = (["line", "dot", "beside"] as const).filter((mark) => names[mark]?.of.length);
  if (drawn.length < 2) return null;
  return (
    <div className="line-chart__legend">
      {drawn.map((mark) => (
        <span key={mark} className="line-chart__legend-one">
          <span className={cls("line-chart__mark", { of: mark })} />
          {names[mark]?.name}
        </span>
      ))}
    </div>
  );
}

function Bars({
  name,
  of,
  seen,
  x,
  width,
  picks,
}: Named<{ at: number; value: number }> & {
  seen: number | undefined;
  x: (at: number) => number;
  width: number;
  /** 선이 없으면 막대에서 고른다. */
  picks: Picks | undefined;
}) {
  const most = Math.max(1, ...of.map(({ value }) => value));
  return (
    <div className="line-chart__bars" {...picks}>
      <span className="line-chart__bars-name">{name}</span>
      {of.map(({ at, value }) => (
        <span
          key={at}
          className={cls("line-chart__bar", { picked: at === seen })}
          style={{ left: `${x(at)}%`, width: `${width}%`, height: `${(value / most) * 100}%` }}
        />
      ))}
    </div>
  );
}
