/** @jsxImportSource @perfectory/ui */
import { Button, ConfirmDialog, InfoList, type InfoListProps, MultilineTextField, Stack, Text } from "@perfectory/ui";
import { useMutation } from "@tanstack/react-query";
import { type ReactNode, useEffect, useState } from "react";

interface Act {
  title: string;
  now?: InfoListProps["rows"];
  effects?: ReactNode[];
  memo?: string;
  /** What to write and who reads it. */
  memoHelp?: string;
  memoOptional?: boolean;
  /** The most letters the memo may have. */
  memoMax?: number;
  /** Asks for a second, optional memo under the first, by this name. */
  note?: string;
  danger?: boolean;
  /** Names the state staff decide on, such as its version. */
  seen?: string | number | undefined;
  onConfirm: (memo: string, note: string) => Promise<unknown>;
  /** What a failure means to staff; nothing when `children` say it. */
  refusal: (error: Error) => string | undefined;
  /** What else the act asks, above the memo. Each field says what it lacks in its own `check`. */
  children?: ReactNode;
}

/**
 * A button whose act staff cannot take back. Its dialog shows how things stand now and what the press does, takes the
 * act's own memo when it needs one, and stays open with the refusal when the act fails. When what staff decide on
 * changes under the open dialog, the act waits until they have closed it and seen the change.
 */
export function ConfirmAction({
  label,
  confirm = label,
  main,
  size = "m",
  disabled = false,
  ...act
}: Act & {
  label: string;
  /** The dialog's own button, when the label does not say what it does. */
  confirm?: string;
  /** The one act this place is for: the only filled button on it. */
  main?: boolean;
  size?: "s" | "m";
  disabled?: boolean;
}) {
  const [open, setOpen] = useState(false);
  return (
    <>
      <Button
        size={size}
        color={main ? "brand" : "neutral"}
        variant={main ? "fill" : "weak"}
        disabled={disabled}
        onPress={() => setOpen(true)}
      >
        {label}
      </Button>
      <ActDialog {...act} open={open} onClose={() => setOpen(false)} confirm={confirm} />
    </>
  );
}

/** The dialog of [`ConfirmAction`] alone, for an act that something else than its button opens. */
export function ActDialog({
  open,
  onClose,
  title,
  confirm,
  now,
  effects,
  memo,
  memoHelp,
  memoOptional = false,
  memoMax,
  note,
  danger = false,
  seen,
  onConfirm,
  refusal,
  children,
}: Act & { open: boolean; onClose: () => void; confirm: string }) {
  const [was, setWas] = useState(open);
  const [openedOn, setOpenedOn] = useState(seen);
  if (was !== open) {
    setWas(open);
    if (open) setOpenedOn(seen);
  }
  // Kept when the act fails or the dialog closes.
  const [written, setWritten] = useState("");
  const [noted, setNoted] = useState("");
  const act = useMutation({
    mutationFn: () => onConfirm(written.trim(), noted.trim()),
    onSuccess: () => {
      onClose();
      setWritten("");
      setNoted("");
    },
  });
  const { reset } = act;
  useEffect(() => {
    if (open) reset();
  }, [open, reset]);
  // The act itself may bring the new state in just before it ends.
  const moved = open && was && !act.isPending && openedOn !== seen;
  return (
    <ConfirmDialog
      open={open}
      onClose={onClose}
      title={title}
      confirm={confirm}
      danger={danger}
      loading={act.isPending}
      error={
        moved
          ? "창을 연 뒤에 내용이 바뀌었습니다. 창을 닫고 바뀐 내용을 확인한 뒤 다시 누르세요."
          : act.error
            ? refusal(act.error)
            : undefined
      }
      onConfirm={() => moved || act.mutate()}
    >
      <Stack gap="16">
        {now && <InfoList rows={now} />}
        {effects && (
          <Stack gap="4">
            <Text as="h3" typography="body-small" strong>
              누르면
            </Text>
            <Stack as="ul" gap="4">
              {effects.map((effect, at) => (
                <li key={at}>
                  <Text typography="body-small">{effect}</Text>
                </li>
              ))}
            </Stack>
          </Stack>
        )}
        {children}
        {memo !== undefined && (
          <MultilineTextField
            label={memo}
            {...(memoHelp ? { help: memoHelp } : {})}
            {...(memoMax ? { maxLength: memoMax } : {})}
            required={!memoOptional}
            value={written}
            onChange={setWritten}
          />
        )}
        {note && (
          <MultilineTextField label={note} {...(memoMax ? { maxLength: memoMax } : {})} value={noted} onChange={setNoted} />
        )}
      </Stack>
    </ConfirmDialog>
  );
}
