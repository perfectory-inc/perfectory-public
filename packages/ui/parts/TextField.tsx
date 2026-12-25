"use client";

import { type ReactNode, type RefObject, useEffect, useRef, useState } from "react";
import { Button } from "react-aria-components/Button";
import { Group } from "react-aria-components/Group";
import { Input } from "react-aria-components/Input";
import { Label } from "react-aria-components/Label";
import { TextArea } from "react-aria-components/TextArea";
import { TextField as Base } from "react-aria-components/TextField";
import { cls } from "../cls";
import { Button as Press } from "./Button";
import { checked, type FieldCheck, FieldNote } from "./FieldNote";
import { IconButton } from "./IconButton";
import { Menu, type MenuProps } from "./Menu";
import { Text } from "./Text";
import { useFilePick } from "./useFilePick";
import { useWritten } from "./written";

export type MultilineTextFieldProps = FieldCheck & {
  label: string;
  /** 무엇을 적고 누가 보는지. */
  help?: string;
  value: string;
  onChange: (value: string) => void;
  /** 빈 채로 할 일을 누르면 적어 달라고 한다. 더 할 말이 있으면 `check` 로 준다. */
  required?: boolean;
  maxLength?: number;
};

export type TextFieldProps = MultilineTextFieldProps & {
  /** 휴대폰에서 어떤 자판을 띄울지. */
  inputMode?: "text" | "numeric" | "decimal" | "tel" | "email";
  size?: "m" | "l";
  /** 칸 안 오른쪽 끝의 단위: `m`, `kW`. */
  unit?: string;
  /** 이름은 왼쪽, 짧은 칸은 오른쪽 끝. 짧은 수가 줄줄이 있을 때. */
  row?: boolean;
  /** 비밀번호. 「보기」를 눌러야 보인다. */
  secret?: boolean;
  /** 브라우저가 채워 줄 것: `username`, `current-password`, `new-password`. */
  autoComplete?: string;
  /** 칸 바로 옆의 단추: 「찾기」. 칸 밑에 말이 떠도 칸과 나란하다. */
  action?: ReactNode;
};

/** 한 줄로 적는 칸. */
export function TextField({
  inputMode = "text",
  size = "m",
  unit,
  row,
  secret = false,
  autoComplete,
  action,
  ...field
}: TextFieldProps) {
  const [seen, setSeen] = useState(false);
  const box = (
    <FieldBox size={size} row={row}>
      <Input inputMode={inputMode} className={cls("text-field__input", { row })} />
      {unit ? <span className="text-field__unit">{unit}</span> : null}
      {secret ? (
        <Button
          aria-label={`${field.label} ${seen ? "숨기기" : "보기"}`}
          onPress={() => setSeen(!seen)}
          className={(state) =>
            `${cls("pressable", { size: "small" })} ${cls("text-field__see", {}, state)}`
          }
        >
          {seen ? "숨기기" : "보기"}
        </Button>
      ) : null}
    </FieldBox>
  );
  return (
    <Field
      {...field}
      row={row}
      type={secret && !seen ? "password" : "text"}
      {...(autoComplete ? { autoComplete } : {})}
    >
      {action ? (
        <div className="text-field__line">
          {box}
          {action}
        </div>
      ) : (
        box
      )}
    </Field>
  );
}

/** 여러 줄로 적는 칸. 적는 만큼 길어지다가 안에서 밀린다. `onSend` 를 주면 대화의 글을 보내는 칸이다. */
export function MultilineTextField(
  props:
    | (MultilineTextFieldProps & {
        /** 글 한 편을 적는다: 화면만큼 길어진 뒤에 밀린다. */
        tall?: boolean;
        onSend?: never;
      })
    | SendFieldProps,
) {
  if (props.onSend) return <SendField {...props} />;
  const { tall, onSend: _, ...field } = props;
  return (
    <Field {...field}>
      <TextArea className={(state) => cls("text-field__box", { multiline: true, tall }, state)} />
    </Field>
  );
}

type SendFieldProps = Pick<
  MultilineTextFieldProps,
  "label" | "value" | "onChange" | "maxLength"
> & {
  /** 「보내기」. 빈 글은 보내지 않고 칸으로 돌아온다. 칸을 비우는 것은 화면의 일이다. */
  onSend: () => void;
  /** 주면 사진도 붙인다. 사진이 있으면 글이 비어도 보낸다. */
  photos?: {
    /** `src` 는 아직 준비하는 중이면 없다. */
    picked: { id: string; src?: string | undefined }[];
    /** 고르거나 끌어다 놓은 것, 여러 장. 형식과 수는 받는 쪽이 본다. */
    onPick: (files: File[]) => void;
    onRemove: (id: string) => void;
    /** 고른 사진 위의 안내: 올리면 안 되는 것. */
    note: string;
  };
  /** 글 말고 보낼 것들. 「더하기」 안에 사진 다음으로 늘어선다. */
  more?: MenuProps["items"];
  /** 답하는 글. 적는 칸 위에 보인다. */
  quote?: { who: string; text: string; onRemove: () => void } | undefined;
  /** 적는 칸. 화면이 말을 넣거나 답할 글을 고른 뒤 이어서 적게 할 때 쓴다. */
  box?: RefObject<HTMLTextAreaElement | null>;
};

/** 이름은 눈에 보이지 않고, 빈 칸에 무엇을 적을지가 보인다. */
function SendField({
  label,
  value,
  onChange,
  maxLength = 2000,
  onSend,
  photos,
  more = [],
  quote,
  box: given,
}: SendFieldProps) {
  const own = useRef<HTMLTextAreaElement>(null);
  const box = given ?? own;
  const answering = quote && `${quote.who} ${quote.text}`;
  // 답할 글을 골랐으면 바로 적는다.
  // biome-ignore lint/correctness/useExhaustiveDependencies: 답할 글이 바뀔 때만 본다.
  useEffect(() => {
    if (answering) box.current?.focus();
  }, [answering]);
  const send = () => {
    if (value.trim() || photos?.picked.length) onSend();
    // 이어서 적는다. 휴대폰의 자판도 내려가지 않는다.
    box.current?.focus();
  };
  const drop = () => {
    quote?.onRemove();
    box.current?.focus();
  };
  const pick = useFilePick(undefined, (files) => {
    photos?.onPick(files);
    box.current?.focus();
  });
  const items: MenuProps["items"] = [
    ...(photos
      ? [{ label: "사진", icon: "camera" as const, onPress: () => pick.input.current?.click() }]
      : []),
    ...more,
  ];
  const line = (
    <Base
      aria-label={label}
      value={value}
      onChange={onChange}
      maxLength={maxLength}
      className="send-field"
      onKeyDown={(event) => {
        const { isComposing, keyCode } = event.nativeEvent;
        // 229: 사파리는 한글을 맺는 Enter 를 다 적은 뒤의 것으로 알린다.
        if (event.key !== "Enter" || event.shiftKey || isComposing || keyCode === 229) return;
        // 손가락 자판에는 Shift+Enter 가 없다. 거기서는 줄을 바꾸고 단추로 보낸다.
        if (matchMedia("(pointer: coarse)").matches) return;
        event.preventDefault();
        send();
      }}
    >
      {items.length > 0 ? (
        <Menu
          label="더 보낼 것"
          trigger={<IconButton opens icon="plus" size="l" label="더 보내기" />}
          items={items}
        />
      ) : null}
      <TextArea
        ref={box}
        rows={1}
        placeholder={`${objectOf(label)} 적어 주세요`}
        className={(state) => cls("text-field__box", { multiline: true, send: true }, state)}
      />
      <Press size="l" onPress={send}>
        보내기
      </Press>
    </Base>
  );
  return (
    <div className={cls("send-photos", { over: pick.over })} {...(photos ? pick.drop : {})}>
      {photos ? (
        // 같은 사진을 뺐다가 다시 고를 수 있게 비운다.
        <input
          ref={pick.input}
          type="file"
          multiple
          accept="image/*"
          hidden
          aria-label="보낼 사진"
          onChange={({ currentTarget }) => {
            pick.take(currentTarget.files);
            currentTarget.value = "";
          }}
        />
      ) : null}
      {quote ? (
        <div className="send-quote">
          <span className="send-quote__words">
            <Text typography="caption" strong>
              {quote.who}에게 답장
            </Text>
            <span className="send-quote__text">{quote.text}</span>
          </span>
          <IconButton icon="close" size="s" label="답장 그만두기" onPress={drop} />
        </div>
      ) : null}
      {photos && photos.picked.length > 0 ? (
        <>
          <Text typography="caption" color="secondary">
            {photos.note}
          </Text>
          <ul aria-label="고른 사진" className="send-photos__row">
            {photos.picked.map(({ id, src }, at) => (
              <li key={id} className="send-photos__one">
                {src ? <img src={src} alt="" className="send-photos__image" /> : null}
                <span className="send-photos__remove">
                  <IconButton
                    icon="close"
                    size="s"
                    variant="float"
                    label={`사진 ${at + 1} 빼기`}
                    onPress={() => {
                      photos.onRemove(id);
                      box.current?.focus();
                    }}
                  />
                </span>
              </li>
            ))}
          </ul>
        </>
      ) : null}
      {line}
    </div>
  );
}

/** 「매매가를」, 「지번을」. 한글로 끝나지 않는 이름은 조사를 가릴 수 없다. */
function objectOf(label: string) {
  const last = label.charCodeAt(label.length - 1) - 0xac00;
  if (!(last >= 0 && last < 11172)) return `${label} 칸을`;
  return label + (last % 28 ? "을" : "를");
}

export function FieldBox({
  size,
  row,
  children,
}: {
  size: "m" | "l" | "xl";
  row?: boolean | undefined;
  children: ReactNode;
}) {
  return (
    <Group
      className={({ isHovered, isFocusWithin, isInvalid, isDisabled }) =>
        cls("text-field__box", { size, row }, { isHovered, isFocusWithin, isInvalid, isDisabled })
      }
    >
      {children}
    </Group>
  );
}

export function Field({
  label,
  help,
  required = false,
  maxLength = 2000,
  check,
  name,
  row,
  type = "text",
  value,
  onChange,
  children,
  ...field
}: MultilineTextFieldProps & {
  row?: boolean | undefined;
  type?: "text" | "password";
  autoComplete?: string;
  children: ReactNode;
}) {
  const wrong =
    check ?? (required && !value.trim() ? `${objectOf(label)} 적어 주세요.` : undefined);
  const box = useRef<HTMLDivElement>(null);
  useWritten(box, value, onChange);
  const was = useRef(wrong);
  // 고치는 순간 말이 사라진다. React Aria 는 칸을 떠날 때의 `change` 에서야 다시 본다.
  useEffect(() => {
    if (was.current && !wrong)
      box.current?.querySelector("input, textarea")?.dispatchEvent(new Event("change"));
    was.current = wrong;
  }, [wrong]);
  return (
    <Base
      {...field}
      {...checked({ check: wrong, ...(name ? { name } : {}) })}
      ref={box}
      type={type}
      value={value}
      onChange={onChange}
      isRequired={required}
      maxLength={maxLength}
      className={cls("text-field", { row })}
    >
      {({ isInvalid }) => (
        <>
          <Label className="text-field__label">{label}</Label>
          {children}
          <FieldNote help={help} bad={isInvalid} />
        </>
      )}
    </Base>
  );
}
