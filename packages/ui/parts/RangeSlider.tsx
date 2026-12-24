"use client";

import { useLayoutEffect, useRef, useState } from "react";
import { Slider, SliderFill, SliderThumb, SliderTrack } from "react-aria-components/Slider";
import { cls } from "../cls";

export type Range = { min?: number; max?: number };

export type RangeSliderProps = {
  label: string;
  /** 손잡이가 멈추는 값들, 작은 것부터. 양 끝은 끝없음이다. */
  stops: number[];
  /** 끝까지 연 쪽은 없다. 둘 다 없으면 전체. */
  value: Range;
  /** 손을 놓았을 때 알린다. */
  onChange: (value: Range) => void;
  /** 값을 읽는 말: `10억`. */
  say: (value: number) => string;
};

/** 어디부터 어디까지인지 손잡이 둘로 고른다. */
export function RangeSlider({ label, stops, value, onChange, say }: RangeSliderProps) {
  const end = stops.length - 1;
  const near = (wanted: number) =>
    stops.reduce(
      (best, stop, at) =>
        Math.abs(stop - wanted) < Math.abs((stops[best] ?? 0) - wanted) ? at : best,
      0,
    );
  const placed = [
    value.min === undefined ? 0 : near(value.min),
    value.max === undefined ? end : near(value.max),
  ];
  // 키보드는 옮기고 놓는 것을 한 번에 알린다. 놓을 때 읽을 자리는 다시 그리기를 기다리지 않는다.
  const moved = useRef(placed);
  const [moving, setMoving] = useState<number[]>();
  const [from = 0, to = end] = moving ?? placed;
  const low = from === 0 ? undefined : stops[from];
  const high = to === end ? undefined : stops[to];
  const spoken = [low, high].map((stop) => (stop === undefined ? "끝없음" : say(stop)));
  const [least, most] = spoken;
  const text =
    low === undefined
      ? high === undefined
        ? "전체"
        : `${most}까지`
      : high === undefined
        ? `${least}부터`
        : `${least} ~ ${most}`;

  // 손잡이는 몇째 자리인지로 움직인다. 화면 읽는 기기는 그 자리의 값을 읽어야 한다.
  const thumbs = [useRef<HTMLInputElement>(null), useRef<HTMLInputElement>(null)];
  useLayoutEffect(() => {
    thumbs.forEach((thumb, at) => {
      thumb.current?.setAttribute("aria-valuetext", spoken[at] ?? "");
    });
  });

  return (
    <Slider
      aria-label={label}
      minValue={0}
      maxValue={end}
      value={[from, to]}
      onChange={([a = 0, b = end]) => {
        // 두 손잡이는 겹치지 않는다. 옮기는 쪽이 한 자리 앞에서 멈춘다.
        const next = a < b ? [a, b] : a === from ? [a, a + 1] : [b - 1, b];
        moved.current = next;
        setMoving(next);
      }}
      onChangeEnd={() => {
        const [a = 0, b = end] = moved.current;
        const [min, max] = [stops[a], stops[b]];
        setMoving(undefined);
        onChange({
          ...(a === 0 || min === undefined ? {} : { min }),
          ...(b === end || max === undefined ? {} : { max }),
        });
      }}
      className="range-slider"
    >
      <div className="range-slider__head">
        <span>{label}</span>
        <output className="range-slider__value">{text}</output>
      </div>
      <SliderTrack className="range-slider__track">
        <div className="range-slider__line" />
        <SliderFill className={cls("range-slider__fill", { all: text === "전체" })} />
        {thumbs.map((thumb, at) => {
          const name = at === 0 ? "가장 작게" : "가장 크게";
          return (
            <SliderThumb
              key={name}
              index={at}
              inputRef={thumb}
              aria-label={`${label} ${name}`}
              className={({ isHovered, isFocusVisible, isDragging }) =>
                `${cls("pressable", { size: "small" })} ${cls("range-slider__thumb", {}, { isHovered, isFocusVisible, isDragging })}`
              }
            />
          );
        })}
      </SliderTrack>
    </Slider>
  );
}
