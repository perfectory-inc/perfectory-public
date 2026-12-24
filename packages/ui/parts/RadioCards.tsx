"use client";

import { RadioButton, RadioField, RadioGroup } from "react-aria-components/RadioGroup";
import { cls } from "../cls";
import { checked, type FieldCheck, FieldNote } from "./FieldNote";
import { Icon, type IconName } from "./Icon";
import { Text } from "./Text";

export type RadioCardsProps<Value extends string> = FieldCheck & {
  /** 무엇을 고르는지. 바로 위에 같은 글이 보이면 그 글을 그대로 준다. */
  label: string;
  items: { value: Value; label: string; note?: string; icon?: IconName }[];
  /** 아직 고르지 않았으면 없다. */
  value: Value | undefined;
  onChange: (value: Value) => void;
  /** 짧은 것 두셋을 가로로 나란히. */
  row?: boolean;
};

/** 카드 가운데 하나를 고른다. */
export function RadioCards<Value extends string>({
  label,
  items,
  value,
  onChange,
  row,
  ...check
}: RadioCardsProps<Value>) {
  return (
    <RadioGroup
      {...checked(check)}
      // 고른 것이 없으면 React Aria 가 `validate` 를 부르지 않는다. 브라우저의 「필수」로 막고 말은 우리가 한다.
      isRequired={value === undefined && check.check !== undefined}
      aria-label={label}
      value={value ?? null}
      onChange={(key) => {
        const picked = items.find((item) => item.value === key);
        if (picked) onChange(picked.value);
      }}
      className="radio-cards"
    >
      {({ isInvalid }) => (
        <>
          <div className={cls("radio-cards__list", { row })}>
            {items.map((item) => (
              <RadioField key={item.value} value={item.value} className="radio-cards__item">
                <RadioButton
                  className={(state) =>
                    `${cls("pressable", { size: "wide" })} ${cls("radio-cards__card", { row }, { ...state, isInvalid })}`
                  }
                >
                  {item.icon ? <Icon name={item.icon} size={24} /> : null}
                  <span className="radio-cards__words">
                    <Text typography="body" strong>
                      {item.label}
                    </Text>
                    {item.note ? (
                      <Text typography="caption" color="tertiary">
                        {item.note}
                      </Text>
                    ) : null}
                  </span>
                  {item.value === value && !row ? <Icon name="check" /> : null}
                </RadioButton>
              </RadioField>
            ))}
          </div>
          <FieldNote bad={isInvalid} missing={check.check} />
        </>
      )}
    </RadioGroup>
  );
}
