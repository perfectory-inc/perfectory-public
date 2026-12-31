/** @jsxImportSource @perfectory/ui */
import { Button, Stack, Text } from "@perfectory/ui";

/** The buttons under what is shown one at a time, and which of how many it is. */
export function Turn({
  word,
  unit = word,
  at,
  count,
  onTurn,
}: {
  /** What is turned: 쪽, 사진. */
  word: string;
  /** What it is counted in. */
  unit?: string;
  /** From 1. */
  at: number;
  count: number;
  onTurn: (at: number) => void;
}) {
  if (count < 2) return null;
  return (
    <Stack row gap="8">
      <Button size="s" color="neutral" variant="weak" disabled={at === 1} onPress={() => onTurn(at - 1)}>
        앞 {word}
      </Button>
      <div aria-live="polite">
        <Text typography="body-small">
          {at} / {count}
          {unit}
        </Text>
      </div>
      <Button size="s" color="neutral" variant="weak" disabled={at === count} onPress={() => onTurn(at + 1)}>
        다음 {word}
      </Button>
    </Stack>
  );
}
