"use client";

import { useId } from "react";
import { Button } from "react-aria-components/Button";
import { FileTrigger } from "react-aria-components/FileTrigger";
import { cls } from "../cls";
import type { FieldCheck } from "./FieldNote";
import { Icon, type IconName } from "./Icon";
import { Text } from "./Text";
import { useFilePick } from "./useFilePick";

export type FileUploadProps = Pick<FieldCheck, "check"> & {
  /** 무슨 서류인지: 「등기부등본」. */
  label: string;
  /** 어떤 파일이면 되는지. 끌어다 놓아도 된다는 말은 부품이 뒤에 붙인다. */
  help: string;
  icon?: IconName;
  /** 올린 파일의 이름. */
  done?: string | undefined;
  /** 고른 파일을 열어 보는 중. */
  loading?: boolean;
  /** 방금 고른 파일이 틀린 이유와 할 일. 바로 보이고, 그동안 `done` 은 보이지 않는다. */
  wrong?: string | undefined;
  /** 고르는 창에서 먼저 보일 형식: `image/*`, `application/pdf`. 받을지는 받는 쪽이 정한다. */
  accept?: string[];
  onPick: (file: File) => void;
};

/** 파일 하나를 고르거나 끌어다 놓는다. */
export function FileUpload({
  label,
  help,
  icon = "document",
  done: picked,
  loading = false,
  wrong,
  accept,
  check,
  onPick,
}: FileUploadProps) {
  const pick = useFilePick(check, ([file]) => file && onPick(file), wrong);
  const done = wrong ? undefined : picked;
  const note = useId();
  return (
    <div className="file-upload" {...pick.drop}>
      <FileTrigger
        ref={pick.input}
        {...(accept ? { acceptedFileTypes: accept } : {})}
        onSelect={pick.take}
      >
        <Button
          ref={pick.button}
          isPending={loading}
          {...(pick.bad ? { "aria-describedby": note } : {})}
          className={(state) =>
            `${cls("pressable", { size: "wide" })} ${cls("file-upload__box", { done: Boolean(done), over: pick.over, bad: Boolean(pick.bad) }, state)}`
          }
        >
          <Icon name={done ? "check" : icon} size={24} />
          <span className="file-upload__words">
            <Text typography="body-small" strong>
              {label}
            </Text>
            <Text typography="caption" color="tertiary">
              {loading ? "열어 보고 있어요" : (done ?? help)}
              {loading || done ? null : <span className="drop-hint">. 끌어다 놓아도 돼요</span>}
            </Text>
          </span>
          <Text typography="body-small" color="brand" strong>
            {done ? "바꾸기" : "고르기"}
          </Text>
        </Button>
      </FileTrigger>
      {pick.bad ? (
        <span
          key={wrong}
          id={note}
          {...(wrong ? { role: "alert" } : {})}
          className="field-note field-note--bad"
        >
          {pick.bad}
        </span>
      ) : null}
    </div>
  );
}
