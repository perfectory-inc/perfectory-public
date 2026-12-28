"use client";

import { type CalendarDate, parseDate } from "@internationalized/date";
import { useState } from "react";
import { Button } from "react-aria-components/Button";
import {
  Calendar,
  CalendarCell,
  CalendarGrid,
  CalendarGridBody,
  CalendarGridHeader,
  CalendarHeaderCell,
  CalendarHeading,
} from "react-aria-components/Calendar";
import { DatePicker as Base, DateInput, DateSegment } from "react-aria-components/DatePicker";
import { Dialog } from "react-aria-components/Dialog";
import { Group } from "react-aria-components/Group";
import { Popover } from "react-aria-components/Popover";
import { cls } from "../cls";
import { checked, type FieldCheck, FieldNote } from "./FieldNote";
import { Icon } from "./Icon";

export type DatePickerProps = FieldCheck & {
  /** 칸 안에 흐리게 보이는 이름. `above` 면 칸 위에 보인다. */
  label: string;
  /** `2026-12-25` */
  value: string | undefined;
  onChange: (value: string | undefined) => void;
  size?: "s" | "m";
  /** 이름은 칸 위로, 칸은 끝까지: 적는 칸들과 나란히 설 때. */
  above?: boolean;
  /** 달력에서 이보다 앞의 날은 고르지 못한다: `2026-12-25`. 쳐 넣은 날은 `check` 로 살핀다. */
  min?: string;
  /** 고른 날의 요일을 같이 보인다: 만날 날. */
  weekday?: boolean;
};

const WEEKDAY = new Intl.DateTimeFormat("ko-KR", { weekday: "long", timeZone: "UTC" });

/** 주소에서 온 값은 날짜가 아닐 수 있다. */
function dateOf(value: string | undefined): CalendarDate | null {
  try {
    return value ? parseDate(value) : null;
  } catch {
    return null;
  }
}

/** 날짜 하나. 쳐 넣거나 달력에서 고른다. */
export function DatePicker({
  label,
  value,
  onChange,
  size = "s",
  above = false,
  min,
  weekday,
  ...check
}: DatePickerProps) {
  const from = dateOf(min);
  const [draft, setDraft] = useState(() => dateOf(value));
  const [seen, setSeen] = useState(value);
  const [open, setOpen] = useState(false);
  if (seen !== value) {
    setSeen(value);
    setDraft(dateOf(value));
  }
  const take = (date: CalendarDate | null) => {
    const next = date?.toString();
    if (next !== value) onChange(next);
  };
  const name = (
    <span className={above ? "text-field__label" : "field__label"} aria-hidden="true">
      {label}
    </span>
  );
  const icon = (state: object) =>
    `${cls("pressable", { size: "small" })} ${cls("date-picker__open", {}, state)}`;
  return (
    <Base<CalendarDate>
      {...checked(check)}
      isRequired={!draft && check.check !== undefined}
      aria-label={label}
      className={cls("select", { above })}
      value={draft}
      isOpen={open}
      onOpenChange={setOpen}
      // 쳐 넣는 동안의 날짜는 아직 고른 날이 아니다(해를 한 자 칠 때마다 다른 날이다). 칸을 떠날 때 받는다.
      onChange={(date) => {
        setDraft(date);
        if (open) take(date);
      }}
      onBlur={() => take(draft)}
    >
      {above ? name : null}
      <Group
        className={({ isHovered, isFocusWithin, isDisabled, isInvalid }) =>
          cls("field", { size }, { isHovered, isFocusWithin, isDisabled, isInvalid })
        }
      >
        {above ? null : name}
        <DateInput className="date-picker__input">
          {(segment) => (
            <DateSegment
              segment={segment}
              className={({ isPlaceholder, isFocused }) =>
                cls("date-picker__segment", {}, { isPlaceholder, isFocused })
              }
            />
          )}
        </DateInput>
        {weekday && draft ? <span>{WEEKDAY.format(draft.toDate("UTC"))}</span> : null}
        <Button className={icon}>
          <Icon name="calendar" size={16} />
        </Button>
      </Group>
      <Popover offset={6} className={(state) => cls("popover", {}, state)}>
        <Dialog className="date-picker__body" aria-label={label}>
          <Calendar {...(from && { minValue: from })}>
            <div className="date-picker__head">
              <Button slot="previous" className={icon}>
                <Icon name="back" size={16} />
              </Button>
              <CalendarHeading className="date-picker__title" />
              <Button slot="next" className={icon}>
                <Icon name="right" size={16} />
              </Button>
            </div>
            <CalendarGrid className="date-picker__grid">
              <CalendarGridHeader>
                {(day) => (
                  <CalendarHeaderCell className="date-picker__weekday">{day}</CalendarHeaderCell>
                )}
              </CalendarGridHeader>
              <CalendarGridBody>
                {(date) => (
                  <CalendarCell
                    date={date}
                    className={(state) =>
                      `${cls("pressable")} ${cls("date-picker__day", {}, state)}`
                    }
                  />
                )}
              </CalendarGridBody>
            </CalendarGrid>
          </Calendar>
          {draft ? (
            <Button
              slot={null}
              className={(state) =>
                `${cls("pressable")} ${cls("text-button", { size: "body-small", color: "neutral" }, state)}`
              }
              onPress={() => {
                setDraft(null);
                setOpen(false);
                take(null);
              }}
            >
              날짜 지우기
            </Button>
          ) : null}
        </Dialog>
      </Popover>
      <FieldNote bad missing={check.check} />
    </Base>
  );
}
