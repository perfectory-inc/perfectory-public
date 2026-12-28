"use client";

import { type KeyboardEvent, useEffect, useRef, useState } from "react";
import { Button } from "react-aria-components/Button";
import { ComboBox } from "react-aria-components/ComboBox";
import { Group } from "react-aria-components/Group";
import { Header } from "react-aria-components/Header";
import { Input } from "react-aria-components/Input";
import { ListBox, ListBoxItem, ListBoxSection } from "react-aria-components/ListBox";
import { Popover } from "react-aria-components/Popover";
import { cls } from "../cls";
import { Icon, type IconName } from "./Icon";
import { Scroll } from "./Scroll";
import { Text } from "./Text";
import { useWritten } from "./written";

export type SearchSuggestProps = {
  /** 무엇으로 찾는지. 빈 칸에 흐리게 보인다. */
  label: string;
  /** 칸에 적힌 말. */
  value: string;
  onChange: (value: string) => void;
  /** 그 말로 찾은 것. 빈 칸이면 최근에 찾은 것을 준다. 빈 묶음은 보이지 않는다. */
  groups: {
    title: string;
    items: { id: string; icon: IconName; label: string; note?: string }[];
  }[];
  /** 하나를 골랐다. Enter 만 치면 맨 위의 것이다. */
  onPick: (id: string) => void;
  /** `groups` 가 아직 지금 적힌 말의 것이 아니다. 앞서 찾은 것은 그대로 두고 기다린다. */
  loading?: boolean;
  /** 찾은 것이 없을 때의 말. */
  none: string;
};

const writing = (target: EventTarget | null) =>
  target instanceof HTMLElement &&
  (target.isContentEditable || target.matches("input, textarea, select"));

/** 치는 대로 아래에 찾은 것이 나온다. `/` 를 누르면 여기로 온다. */
export function SearchSuggest({
  label,
  value,
  onChange,
  groups,
  onPick,
  loading = false,
  none,
}: SearchSuggestProps) {
  const [open, setOpen] = useState(false);
  const input = useRef<HTMLInputElement>(null);
  useWritten(input, value, onChange);
  const found = groups.filter(({ items }) => items.length > 0);
  const pick = (id: string) => {
    // React Aria 는 누른 그 순간에 칸을 떠난 초점을 되돌린다. 한 그림 뒤에 떠난다.
    requestAnimationFrame(() => input.current?.blur());
    onPick(id);
  };

  useEffect(() => {
    const listen = (event: globalThis.KeyboardEvent) => {
      const alone = !(event.ctrlKey || event.metaKey || event.altKey);
      if (event.key !== "/" || !alone || event.defaultPrevented || writing(event.target)) return;
      event.preventDefault();
      input.current?.focus();
    };
    addEventListener("keydown", listen);
    return () => removeEventListener("keydown", listen);
  }, []);

  // 화살표로 고르지 않고 Enter 를 치면 맨 위의 것. 한글을 짓는 중의 Enter 는 글자를 마치는 것이다.
  const enter = (event: KeyboardEvent) => {
    const first = found[0]?.items[0];
    if (event.key !== "Enter" || event.nativeEvent.isComposing || !open) return;
    if (input.current?.getAttribute("aria-activedescendant")) return;
    event.preventDefault();
    event.stopPropagation();
    // 아직 찾는 중이거나 없으면 목록을 열어 둔다. 앞의 말로 찾은 것을 고르지 않는다.
    if (first && !loading) pick(first.id);
  };

  return (
    <ComboBox
      aria-label={label}
      menuTrigger="focus"
      allowsCustomValue
      allowsEmptyCollection={value.trim() !== ""}
      defaultFilter={() => true}
      inputValue={value}
      onInputChange={onChange}
      onOpenChange={setOpen}
      value={null}
      className={cls("search-suggest", { open })}
    >
      <Group
        onKeyDownCapture={enter}
        className={({ isHovered, isFocusWithin }) =>
          cls("search-suggest__box", {}, { isHovered, isFocusWithin })
        }
      >
        <Icon name="search" size={16} />
        <Input ref={input} placeholder={label} className="search-suggest__input" />
        {value ? (
          <Button
            slot={null}
            aria-label="지우기"
            onPress={() => {
              onChange("");
              input.current?.focus();
            }}
            className={(state) =>
              `${cls("pressable", { size: "small" })} ${cls("search-suggest__clear", {}, state)}`
            }
          >
            <Icon name="close" size={16} />
          </Button>
        ) : open ? null : (
          <span className="search-suggest__key" aria-hidden="true">
            /
          </span>
        )}
      </Group>
      <Popover
        // 고를 것이 아닌 곳을 눌러도 초점은 칸에 남는다. 초점이 떠나면 목록이 닫힌다.
        onMouseDown={(event) => event.preventDefault()}
        offset={6}
        className={({ isEntering, isExiting }) =>
          `${cls("popover", { window: true }, { isEntering, isExiting })} ${cls("popover__in", { wide: true })}`
        }
      >
        <Scroll>
          <ListBox
            aria-label={label}
            className={cls("search-suggest__list", { empty: found.length === 0 })}
          >
            {found.map(({ title, items }) => (
              <ListBoxSection key={title} id={title}>
                <Header className="search-suggest__group">{title}</Header>
                {items.map((item) => (
                  <ListBoxItem
                    key={item.id}
                    id={item.id}
                    textValue={item.label}
                    onAction={() => pick(item.id)}
                    className={(state) =>
                      `${cls("pressable", { size: "wide" })} ${cls("search-suggest__item", {}, state)}`
                    }
                  >
                    {({ isFocused, isHovered }) => (
                      <>
                        <span
                          className={cls("search-suggest__mark", { on: isFocused || isHovered })}
                        >
                          <Icon name={item.icon} size={16} />
                        </span>
                        <span className="search-suggest__words">
                          <Text typography="body-small" strong>
                            {item.label}
                          </Text>
                          {item.note ? (
                            <Text typography="caption" color="tertiary">
                              {item.note}
                            </Text>
                          ) : null}
                        </span>
                      </>
                    )}
                  </ListBoxItem>
                ))}
              </ListBoxSection>
            ))}
          </ListBox>
          {/* 목록 안에 두면 고를 수 있는 줄이 된다. */}
          {found.length === 0 ? (
            <div role="status" className="search-suggest__empty">
              {loading ? "찾고 있어요" : none}
            </div>
          ) : null}
        </Scroll>
      </Popover>
    </ComboBox>
  );
}
