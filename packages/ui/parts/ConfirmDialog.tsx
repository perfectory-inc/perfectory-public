"use client";

import type { ReactNode } from "react";
import { Dialog } from "react-aria-components/Dialog";
import { Heading } from "react-aria-components/Heading";
import { Modal, ModalOverlay } from "react-aria-components/Modal";
import { cls } from "../cls";
import { Button } from "./Button";
import { Text } from "./Text";

export type ConfirmDialogProps = {
  open: boolean;
  /** 하지 않고 닫는다. 하는 중에는 부르지 않는다. */
  onClose: () => void;
  title: string;
  /** 무엇이 바뀌고 무엇을 되돌릴 수 없는지. */
  description?: ReactNode;
  /** 글 한 줄로 모자란 것: 지금의 값, 적거나 고를 것. 주면 창이 넓어진다. */
  children?: ReactNode;
  /** 할 일의 이름. */
  confirm: string;
  onConfirm: () => void;
  /** 적거나 고를 것이 남았다. */
  incomplete?: boolean;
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
  incomplete = false,
  danger,
  loading = false,
  error,
}: ConfirmDialogProps) {
  return (
    <ModalOverlay
      isOpen={open}
      onOpenChange={() => loading || onClose()}
      isKeyboardDismissDisabled={loading}
      className={({ isEntering, isExiting }) => cls("dialog-scrim", {}, { isEntering, isExiting })}
    >
      <Modal
        className={({ isEntering, isExiting }) =>
          cls("dialog", { wide: Boolean(children) }, { isEntering, isExiting })
        }
      >
        <Dialog role="alertdialog" className="dialog__body">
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
                disabled={loading}
                onPress={onClose}
              >
                취소
              </Button>
            </div>
            <div className="dialog__action">
              <Button
                block
                color={danger ? "danger" : "brand"}
                size="l"
                loading={loading}
                disabled={incomplete}
                onPress={onConfirm}
              >
                {confirm}
              </Button>
            </div>
          </div>
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}
