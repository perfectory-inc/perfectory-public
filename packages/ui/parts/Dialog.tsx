"use client";

import type { ReactNode } from "react";
import { Dialog as Base } from "react-aria-components/Dialog";
import { Modal, ModalOverlay } from "react-aria-components/Modal";
import { cls } from "../cls";
import { useBack } from "./escape";
import { useNoToast } from "./Toast";
import { Window } from "./Window";

export type DialogProps = {
  open: boolean;
  onClose: () => void;
  title: string;
  children: ReactNode;
  /** 아래에 늘 붙어 있는 단추들. */
  footer?: ReactNode;
};

/** 읽거나 고를 것이 든 창. 화면 전체를 막는다. 한 번 묻기만 하는 것은 `ConfirmDialog`. */
export function Dialog({ open, onClose, title, children, footer }: DialogProps) {
  return (
    <Overlay open={open} onClose={onClose} look="window">
      <Base className="dialog__window">
        <Window title={title} onClose={onClose} footer={footer}>
          {children}
        </Window>
      </Base>
    </Overlay>
  );
}

/** 어두운 바탕과 그 가운데의 창. */
export function Overlay({
  open,
  onClose,
  locked = false,
  look,
  children,
}: {
  open: boolean;
  onClose: () => void;
  /** 하는 중이라 닫히지 않는다. */
  locked?: boolean;
  look?: "wide" | "window" | undefined;
  children: ReactNode;
}) {
  useBack(open && !locked, onClose);
  useNoToast(open);
  return (
    <ModalOverlay
      isOpen={open}
      isDismissable={look === "window"}
      onOpenChange={() => locked || onClose()}
      isKeyboardDismissDisabled={locked}
      className={({ isEntering, isExiting }) => cls("dialog-scrim", {}, { isEntering, isExiting })}
    >
      <Modal
        className={({ isEntering, isExiting }) =>
          cls("dialog", { look }, { isEntering, isExiting })
        }
      >
        {children}
      </Modal>
    </ModalOverlay>
  );
}
