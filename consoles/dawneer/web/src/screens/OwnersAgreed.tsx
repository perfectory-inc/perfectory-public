/** @jsxImportSource @perfectory/ui */
import { Button, Select, Stack, Text } from "@perfectory/ui";

import type { Owner as OwnerAgreed } from "@perfectory/platform/listing";
import type { StaffDocument } from "@perfectory/platform/member";
import { ownersRead, papersOfAnother } from "../lib/ownership";

const word = (owner: OwnerAgreed) =>
  owner === "self" ? owner : `${owner.power_of_attorney}.${owner.seal_certificate}`;

/** How each owner of the title deed agreed, one line an owner: what publishing a direct listing sends. */
export function OwnersAgreed({
  documents,
  agreed,
  onAgreed,
}: {
  documents: readonly StaffDocument[];
  agreed: readonly (OwnerAgreed | undefined)[];
  onAgreed: (agreed: (OwnerAgreed | undefined)[]) => void;
}) {
  const read = ownersRead(documents);
  const ways: { agreed: OwnerAgreed; label: string }[] = [
    { agreed: "self", label: "매물을 낸 본인이나 그 사업자" },
    ...papersOfAnother(documents),
  ];
  return (
    <Stack gap="8">
      <Text as="h3" typography="body-small" strong>
        등기부의 소유자마다 누가 동의했는지 고르세요
      </Text>
      <Text as="p" typography="body-small" color="tertiary">
        읽은 소유자: {read.length ? read.join(", ") : "없음 (등기부 그림을 보고 고르세요)"}
      </Text>
      {agreed.map((owner, at) => (
        <Stack key={at} row wrap gap="8">
          <Select
            label={`소유자 ${at + 1}`}
            none="고르세요"
            size="m"
            value={owner && word(owner)}
            check={owner ? undefined : "누가 동의했는지 골라 주세요."}
            options={ways.map((way) => ({ value: word(way.agreed), label: way.label }))}
            onChange={(value) => onAgreed(agreed.with(at, ways.find((way) => word(way.agreed) === value)?.agreed))}
          />
          {agreed.length > 1 && (
            <Button size="s" color="neutral" variant="weak" onPress={() => onAgreed(agreed.filter((_, line) => line !== at))}>
              {`소유자 ${at + 1} 빼기`}
            </Button>
          )}
        </Stack>
      ))}
      <Stack row>
        <Button size="s" color="neutral" variant="weak" onPress={() => onAgreed([...agreed, undefined])}>
          소유자 더하기
        </Button>
      </Stack>
    </Stack>
  );
}
