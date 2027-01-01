/** @jsxImportSource @perfectory/ui */
import { Card, Stack, Text } from "@perfectory/ui";
import { mediaFileSrc, storedPhoto } from "@perfectory/ui/photo-src";
import { useState } from "react";

import type { SignedPhoto } from "@perfectory/platform/listing";
import { Turn } from "../components/Turn";
import { ListingPhoto } from "../parts/Paper";

/** A listing's photos one at a time, each asked for when it is turned to: at its largest display size, by the pass its
 * listing's answer carries, and the uploaded file itself behind it. */
export function ListingPhotos({ photos, origin }: { photos: readonly SignedPhoto[]; origin: string }) {
  const [turned, setTurned] = useState(1);
  const at = Math.min(turned, photos.length);
  const photo = photos[at - 1];
  if (!photo) return null;
  const stored = storedPhoto(photo.key, photo.pass);
  const src = stored ? mediaFileSrc({ base: origin, prefix: "media" }, stored) : photo.url;
  return (
    <Card>
      <Stack gap="12">
        <Text as="h2" typography="body" strong>
          사진
        </Text>
        {src && <ListingPhoto key={photo.key} src={src} file={photo.url ?? src} name={`사진 ${at}`} />}
        <Turn word="사진" unit="장" at={at} count={photos.length} onTurn={setTurned} />
      </Stack>
    </Card>
  );
}
