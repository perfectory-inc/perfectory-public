import { Button, Stack } from "@perfectory/ui";

/** 목록의 쪽을 넘긴다. 갈 곳이 없는 버튼은 없다. */
export function PageButtons(go: {
  first?: (() => void) | false | undefined;
  previous?: (() => void) | false | undefined;
  next?: (() => void) | false | undefined;
}) {
  const buttons = [
    ["처음 쪽", go.first],
    ["이전 쪽", go.previous],
    ["다음 쪽", go.next],
  ] as const;
  if (!buttons.some(([, press]) => press)) return null;
  return (
    <Stack row gap="8">
      {buttons.map(
        ([label, press]) =>
          press && (
            <Button key={label} size="s" color="neutral" variant="weak" onPress={press}>
              {label}
            </Button>
          ),
      )}
    </Stack>
  );
}
