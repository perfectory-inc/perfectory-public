/** @jsxImportSource @perfectory/ui */
"use client";

import { formatDistance, formatNumber } from "@perfectory/korean";
import { Button, Form, SegmentedControl, Skeleton, Stack, Text, TextField } from "@perfectory/ui";
import { Read, useRead } from "@perfectory/ui/read";
import { queryOptions } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import { useState } from "react";
import { placeOf } from "@/lib/parcels/place";
import { fetchNearby, type Nearby } from "@/lib/search/data-api";
import { Group, Quiet } from "../../fact";

/** The farthest the server counts, in metres. */
const FARTHEST = 3000;
const OWN = "own";

/** A distance the visitor wrote is said as written, not rounded. */
const reachLabel = (metres: number): string =>
  metres % 1000 === 0 ? formatDistance(metres) : `${formatNumber(metres)}m`;

/** How many 상가 there are around the parcel, within a distance the answer offers or one the visitor writes. */
export function Stores({ pnu, around }: { pnu: string; around: Nearby["stores"] }) {
  const t = useTranslations("parcel.nearby");
  const [picked, setPicked] = useState(String(around[0]?.reach_m));
  const [written, setWritten] = useState("");
  const [asked, setAsked] = useState<number>();
  const own = picked === OWN;
  const read = useRead(
    own && asked !== undefined
      ? queryOptions({
          queryKey: ["panel", "parcel", "nearby", pnu, asked],
          queryFn: async ({ client, signal }) => {
            const { place_id } = await placeOf(client, pnu);
            const { stores } = await fetchNearby(place_id, asked, signal);
            const counted = stores.find(({ reach_m }) => reach_m === asked);
            // A server that does not know the question yet answers its own distances.
            if (!counted) throw new Error(`stores were not counted within ${asked}m`);
            return counted;
          },
          staleTime: 60 * 60_000,
        })
      : null,
  );
  const within = own ? read : Read.of(around.find(({ reach_m }) => String(reach_m) === picked));
  const metres = /^\d+$/.test(written.trim()) ? Number(written) : 0;
  const allowed = metres >= 1 && metres <= FARTHEST;
  const ask = () => setAsked(metres);
  return (
    <Group title={t("stores")}>
      <Stack gap="16">
        <Stack align="start">
          <SegmentedControl
            label={t("reach")}
            value={picked}
            items={[
              ...around.map(({ reach_m }) => ({
                value: String(reach_m),
                label: reachLabel(reach_m),
              })),
              { value: OWN, label: t("ownReach") },
            ]}
            onChange={setPicked}
          />
        </Stack>
        {own && (
          <Form
            onSubmit={() =>
              read.match({
                waiting: ask,
                lost: ({ again }) => (asked === metres ? again() : ask()),
                read: ask,
              })
            }
          >
            <TextField
              label={t("reach")}
              inputMode="numeric"
              unit="m"
              value={written}
              onChange={setWritten}
              check={allowed ? undefined : t("reachRange", { most: FARTHEST })}
              action={
                <Button type="submit" color="neutral" variant="weak">
                  {t("count")}
                </Button>
              }
            />
          </Form>
        )}
        {within.match({
          waiting: () => <Skeleton />,
          lost: () => <Quiet>{t("countFailed")}</Quiet>,
          read: (counted) =>
            counted && (
              <Stack gap="4">
                <Text as="p" typography="body" strong>
                  {t("storesWithin", { reach: reachLabel(counted.reach_m), count: counted.count })}
                </Text>
                <Quiet>{t("straight")}</Quiet>
              </Stack>
            ),
        })}
      </Stack>
    </Group>
  );
}
