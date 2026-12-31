/** @jsxImportSource @perfectory/ui */
"use client";

import { Button, Form, SegmentedControl, Skeleton, Stack, Text, TextField } from "@perfectory/ui";
import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { translationsFrom } from "@/lib/i18n/translations";
import { placeOf } from "@/lib/parcels/place";
import { fetchNearby, type Nearby } from "@/lib/search/data-api";
import { Group, Quiet } from "../../fact";
import text from "./ko.json";

const useTranslations = translationsFrom({ parcel: { nearby: text } });

/** The farthest the server counts, in metres. */
const FARTHEST = 3000;
const OWN = "own";

const reachLabel = (metres: number): string =>
  metres % 1000 === 0 ? `${metres / 1000}km` : `${metres.toLocaleString("ko-KR")}m`;

/** How many 상가 there are around the parcel, within a distance the answer offers or one the visitor writes. */
export function Stores({ pnu, around }: { pnu: string; around: Nearby["stores"] }) {
  const t = useTranslations("parcel.nearby");
  const [picked, setPicked] = useState(String(around[0]?.reach_m));
  const [written, setWritten] = useState("");
  const [asked, setAsked] = useState<number>();
  const own = picked === OWN;
  const read = useQuery({
    queryKey: ["panel", "parcel", "nearby", pnu, asked],
    queryFn: async ({ client, signal }) => {
      const { stores } = await fetchNearby((await placeOf(client, pnu)).place_id, asked, signal);
      const counted = stores.find(({ reach_m }) => reach_m === asked);
      // A server that does not know the question yet answers its own distances.
      if (!counted) throw new Error(`stores were not counted within ${asked}m`);
      return counted;
    },
    staleTime: 60 * 60_000,
    enabled: own && asked !== undefined,
  });
  const within = own ? read.data : around.find(({ reach_m }) => String(reach_m) === picked);
  const metres = /^\d+$/.test(written.trim()) ? Number(written) : 0;
  const allowed = metres >= 1 && metres <= FARTHEST;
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
            onSubmit={() => (read.isError && asked === metres ? read.refetch() : setAsked(metres))}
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
        {own && read.isLoading && <Skeleton />}
        {own && read.isError && <Quiet>{t("countFailed")}</Quiet>}
        {within && (
          <Stack gap="4">
            <Text as="p" typography="body" strong>
              {t("storesWithin", { reach: reachLabel(within.reach_m), count: within.count })}
            </Text>
            <Quiet>{t("straight")}</Quiet>
          </Stack>
        )}
      </Stack>
    </Group>
  );
}
