/** @jsxImportSource @perfectory/ui */
import { Button, ConfirmDialog, InfoList, type InfoListProps, MultilineTextField, Stack, Text } from "@perfectory/ui";
import { useMutation } from "@tanstack/react-query";
import { type ReactNode, useState } from "react";

/**
 * A button whose act staff cannot take back. Its dialog shows how things stand now and what the press does, takes the
 * act's own memo when it needs one, and stays open with the refusal when the act fails.
 */
export function ConfirmAction({
  label,
  title,
  now,
  effects,
  memo,
  memoHelp,
  memoOptional = false,
  main,
  danger = false,
  size = "m",
  disabled = false,
  incomplete = false,
  onConfirm,
  refusal,
  children,
}: {
  label: string;
  title: string;
  now?: InfoListProps["rows"];
  effects: ReactNode[];
  memo?: string;
  /** What to write and who reads it. */
  memoHelp?: string;
  memoOptional?: boolean;
  /** The one act this place is for: the only filled button on it. */
  main?: boolean;
  danger?: boolean;
  size?: "s" | "m";
  disabled?: boolean;
  /** Something the act needs besides the memo is not chosen yet. */
  incomplete?: boolean;
  onConfirm: (memo: string) => Promise<unknown>;
  /** What a failure means to staff. */
  refusal: (error: Error) => string;
  /** What else the act asks, above the memo. */
  children?: ReactNode;
}) {
  const [open, setOpen] = useState(false);
  // Kept when the act fails or the dialog closes.
  const [written, setWritten] = useState("");
  const act = useMutation({
    mutationFn: () => onConfirm(written.trim()),
    onSuccess: () => {
      setOpen(false);
      setWritten("");
    },
  });
  return (
    <>
      <Button
        size={size}
        color={main ? "brand" : "neutral"}
        variant={main ? "fill" : "weak"}
        disabled={disabled}
        onPress={() => {
          act.reset();
          setOpen(true);
        }}
      >
        {label}
      </Button>
      <ConfirmDialog
        open={open}
        onClose={() => setOpen(false)}
        title={title}
        confirm={label}
        danger={danger}
        loading={act.isPending}
        error={act.error ? refusal(act.error) : undefined}
        incomplete={incomplete || (memo !== undefined && !memoOptional && !written.trim())}
        onConfirm={() => act.mutate()}
      >
        <Stack gap="16">
          {now && <InfoList rows={now} />}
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
          {children}
          {memo !== undefined && (
            <MultilineTextField
              label={memo}
              {...(memoHelp ? { help: memoHelp } : {})}
              required={!memoOptional}
              value={written}
              onChange={setWritten}
            />
          )}
        </Stack>
      </ConfirmDialog>
    </>
  );
}
