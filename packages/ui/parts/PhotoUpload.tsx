"use client";

import { useId } from "react";
import { Button } from "react-aria-components/Button";
import { FileTrigger } from "react-aria-components/FileTrigger";
import { cls } from "../cls";
import { Badge } from "./Badge";
import type { FieldCheck } from "./FieldNote";
import { Icon } from "./Icon";
import { Menu } from "./Menu";
import { Text } from "./Text";
import { useFilePick } from "./useFilePick";

export type PhotoUploadProps = Pick<FieldCheck, "check"> & {
  /** 보이는 차례대로. 첫 장이 대표다. */
  photos: { id: string; src: string; loading?: boolean }[];
  /** 고르거나 끌어다 놓은 것, 여러 장. 형식과 크기는 받는 쪽이 본다. */
  onAdd: (files: File[]) => void;
  onMove: (from: number, to: number) => void;
  onRemove: (id: string) => void;
};

/** 사진 여러 장. 누르면 차례를 바꾸거나 뺀다. */
export function PhotoUpload({ photos, onAdd, onMove, onRemove, check }: PhotoUploadProps) {
  const pick = useFilePick(check, onAdd);
  const note = useId();
  return (
    <div className="file-upload" {...pick.drop}>
      <ul className="photo-upload">
        <li className="photo-upload__cell">
          <FileTrigger
            ref={pick.input}
            allowsMultiple
            acceptedFileTypes={["image/*"]}
            onSelect={pick.take}
          >
            <Button
              ref={pick.button}
              {...(pick.bad ? { "aria-describedby": note } : {})}
              className={(state) =>
                `${cls("pressable", { size: "wide" })} ${cls("photo-upload__add", { over: pick.over, bad: Boolean(pick.bad) }, state)}`
              }
            >
              <Icon name="camera" size={24} />
              <Text typography="body-small" strong>
                사진 고르기
              </Text>
              <span className="drop-hint">
                <Text typography="caption" color="tertiary">
                  끌어다 놓아도 돼요
                </Text>
              </span>
            </Button>
          </FileTrigger>
        </li>
        {photos.map(({ id, src, loading = false }, at) => (
          <li key={id} className="photo-upload__cell">
            <Menu
              label={`사진 ${at + 1}`}
              trigger={
                <Button
                  aria-label={`${at === 0 ? "대표 사진" : `사진 ${at + 1}`}, 차례를 바꾸거나 빼기`}
                  className={(state) =>
                    `${cls("pressable", { size: "wide" })} ${cls("photo-upload__photo", { loading }, state)}`
                  }
                >
                  <img src={src} alt="" className="photo-upload__image" />
                  {at === 0 ? (
                    <span className="photo-upload__first">
                      <Badge color="blue">대표</Badge>
                    </span>
                  ) : null}
                </Button>
              }
              items={[
                ...(at > 0
                  ? [
                      { label: "대표 사진으로", onPress: () => onMove(at, 0) },
                      { label: "앞으로", onPress: () => onMove(at, at - 1) },
                    ]
                  : []),
                ...(at < photos.length - 1
                  ? [{ label: "뒤로", onPress: () => onMove(at, at + 1) }]
                  : []),
                {
                  label: "빼기",
                  danger: true,
                  onPress: () => {
                    onRemove(id);
                    // 메뉴가 사라지며 초점을 옮긴 뒤에.
                    requestAnimationFrame(() => pick.button.current?.focus());
                  },
                },
              ]}
            />
          </li>
        ))}
      </ul>
      {pick.bad ? (
        <span id={note} className="field-note field-note--bad">
          {pick.bad}
        </span>
      ) : null}
    </div>
  );
}
