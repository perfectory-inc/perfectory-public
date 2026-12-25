"use client";

import { useRef, useState } from "react";
import { Button } from "react-aria-components/Button";
import { Group } from "react-aria-components/Group";
import { Input } from "react-aria-components/Input";
import { Label } from "react-aria-components/Label";
import { SearchField as Base } from "react-aria-components/SearchField";
import { cls } from "../cls";
import { Icon } from "./Icon";
import { useWritten } from "./written";

export type SearchFieldProps = {
  /** 빈 칸에 흐리게 보이는 이름: 무엇으로 찾는지. 적기 시작하면 보이지 않는다. */
  label: string;
  /** 지금 찾고 있는 말. 찾지 않으면 빈 글. */
  value: string;
  /** Enter 를 치거나 칸을 떠나거나 지웠을 때, 말이 바뀌었으면 알린다. */
  onSearch: (value: string) => void;
  /** 놓인 자리의 너비를 채운다: 좁은 판. */
  wide?: boolean;
};

/** 찾는 말을 적는 칸. 치는 동안에는 찾지 않는다. */
export function SearchField({ label, value, onSearch, wide }: SearchFieldProps) {
  const [draft, setDraft] = useState(value);
  const [seen, setSeen] = useState(value);
  if (seen !== value) {
    setSeen(value);
    setDraft(value);
  }
  const input = useRef<HTMLInputElement>(null);
  useWritten(input, value, setDraft);
  const search = (text: string) => {
    if (text.trim() !== value) onSearch(text.trim());
  };
  return (
    <Base
      value={draft}
      onChange={setDraft}
      onSubmit={search}
      onClear={() => search("")}
      onBlur={() => search(draft)}
    >
      {({ isEmpty }) => (
        <Group className={(state) => cls("field", { size: wide ? "m" : "s", wide }, state)}>
          <span className="field__mark">
            <Icon name="search" size={16} />
          </span>
          <span className={cls("search-field__box", { wide })}>
            <Label className={cls("search-field__label", {}, { isEmpty })}>{label}</Label>
            <Input ref={input} className="search-field__input" />
          </span>
          {isEmpty ? null : (
            <Button
              aria-label="지우기"
              className={(state) =>
                `${cls("pressable", { size: "small" })} ${cls("search-field__clear", {}, state)}`
              }
            >
              <Icon name="close" size={16} />
            </Button>
          )}
        </Group>
      )}
    </Base>
  );
}
