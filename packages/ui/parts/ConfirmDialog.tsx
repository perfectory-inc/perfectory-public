"use client";

import type { KeyboardEvent, ReactNode } from "react";
import { Dialog } from "react-aria-components/Dialog";
import { Heading } from "react-aria-components/Heading";
import { Button } from "./Button";
import { Overlay } from "./Dialog";
import { Form } from "./Form";
import { Text } from "./Text";

export type ConfirmDialogProps = {
  open: boolean;
  /** 하지 않고 닫는다. 하는 중에는 부르지 않는다. */
  onClose: () => void;
  title: string;
  /** 무엇이 바뀌고 무엇을 되돌릴 수 없는지. */
  description?: ReactNode;
  /** 글 한 줄로 모자란 것: 지금의 값, 적거나 고를 것. 주면 창이 넓어진다. 빠진 칸은 자기 `check` 로 말한다. */
  children?: ReactNode;
  /** 할 일의 이름. */
  confirm: string;
  /** 빠진 것이 없을 때만 부른다. */
  onConfirm: () => void;
  /** 하지 않는 단추의 글: 「그대로 두기」. */
  cancel?: string;
  /** 되돌릴 수 없는 일은 붉게. */
  danger?: boolean;
  loading?: boolean;
  /** 실패한 까닭. 창은 열린 채로 있는다. */
  error?: string | undefined;
};

/** 되돌릴 수 없거나 밖으로 나가는 일 앞에서 한 번 묻는다. */
export function ConfirmDialog({
  open,
  onClose,
  title,
  description,
  children,
  confirm,
  onConfirm,
  cancel = "취소",
  danger,
  loading = false,
  error,
}: ConfirmDialogProps) {
  return (
    <Overlay open={open} onClose={onClose} locked={loading} look={children ? "wide" : undefined}>
      <Dialog role="alertdialog" className="dialog__in">
        {/* 닫히며 사라지는 동안에도 단추는 눌린다. */}
        <Form onSubmit={() => open && onConfirm()}>
          {/* biome-ignore lint/a11y/noStaticElementInteractions: 안의 칸에서 올라온 Enter 를 막기만 한다. */}
          <div className="dialog__body" onKeyDown={noEnter}>
            <Heading slot="title" className="dialog__title">
              {title}
            </Heading>
            {description ? (
              <Text as="p" typography="body-small" color="tertiary">
                {description}
              </Text>
            ) : null}
            {children}
            {error ? (
              <Text as="p" typography="body-small" color="danger" role="alert">
                {error}
              </Text>
            ) : null}
            <div className="dialog__actions">
              <div className="dialog__action">
                <Button
                  block
                  color="neutral"
                  variant="weak"
                  size="l"
                  onPress={() => loading || onClose()}
                >
                  {cancel}
                </Button>
              </div>
              <div className="dialog__action">
                <Button
                  block
                  type="submit"
                  color={danger ? "danger" : "brand"}
                  size="l"
                  loading={loading}
                >
                  {confirm}
                </Button>
              </div>
            </div>
          </div>
        </Form>
      </Dialog>
    </Overlay>
  );
}

/** 한 줄 칸에서 Enter 를 쳐도 되돌릴 수 없는 일이 일어나지 않는다. */
function noEnter(event: KeyboardEvent) {
  if (event.key === "Enter" && event.target instanceof HTMLInputElement) event.preventDefault();
}
