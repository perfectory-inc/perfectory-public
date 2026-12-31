/** @jsxImportSource @perfectory/ui */
"use client";

import { Alert, PhotoUpload, Stack, Text } from "@perfectory/ui";
import sellWords from "@/lib/i18n/messages/sell.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import type { Asked } from "./steps";
import type { Uploads } from "./uploads";

const useTranslations = translationsFrom(sellWords);

/** 그림을 잃은 사진의 자리: 저장소에는 있어요. */
const BLANK_IMAGE = "data:image/gif;base64,R0lGODlhAQABAIAAAO7u7gAAACwAAAAAAQABAAACAkQBADs=";

export function PhotoStep({
  answers,
  change,
  uploads,
}: Asked & { readonly uploads: Uploads }): React.ReactElement {
  const t = useTranslations("sell.photo");
  const { photos } = answers;
  return (
    <Stack gap="12">
      {uploads.lost && <Alert>{t("lost")}</Alert>}
      <PhotoUpload
        photos={[
          ...photos.map(({ key, src }) => ({ id: key, src: src || BLANK_IMAGE })),
          ...uploads.waiting.map(({ id, src }) => ({ id, src: src || BLANK_IMAGE, loading: true })),
        ]}
        onAdd={uploads.add}
        onRemove={(id) =>
          change((now) => ({ ...now, photos: now.photos.filter(({ key }) => key !== id) }))
        }
        onMove={(from, to) =>
          change((now) => {
            const moved = now.photos[from];
            return moved && to < now.photos.length
              ? { ...now, photos: now.photos.toSpliced(from, 1).toSpliced(to, 0, moved) }
              : now;
          })
        }
      />
      {photos.length > 0 && (
        <Text typography="caption" color="tertiary">
          {t("press")}
        </Text>
      )}
    </Stack>
  );
}
