"use client";

/**
 * A listing's photos in the order they show: add several at once, move one, make one the cover (the first), remove one.
 *
 * Each file is uploaded as soon as it is picked (lib/listings/photos.ts); the list holds only confirmed keys, so the
 * form never sends a photo the store does not have. `src` is what the browser shows: the file itself for a new photo,
 * the platform's short-lived signed address for one the listing already had.
 */

import { Button, FileUpload } from "@gongzzang/ui";
import { useTranslations } from "next-intl";
import { useState } from "react";
import { toast } from "sonner";

import { refusalOf } from "@/lib/api/refusal";
import { uploadPhoto } from "@/lib/listings/photos";
import { usePhotoAccept, withoutHeic } from "@/lib/media/heic";

/** The platform's reasons a photo is not taken, each said in our words (`listingForm.photos.refused`). */
const REFUSED = ["photo_type", "photo_size", "photos_a_day"] as const;
const MEGABYTE = 1024 * 1024;

export interface ListingPhoto {
  key: string;
  src: string;
}

interface PhotoManagerProps {
  photos: readonly ListingPhoto[];
  onChange: (photos: ListingPhoto[]) => void;
  onBusyChange: (busy: boolean) => void;
}

function moved(photos: readonly ListingPhoto[], from: number, to: number): ListingPhoto[] {
  const next = [...photos];
  const [photo] = next.splice(from, 1);
  if (photo) next.splice(to, 0, photo);
  return next;
}

export function PhotoManager({
  photos,
  onChange,
  onBusyChange,
}: PhotoManagerProps): React.ReactElement {
  const t = useTranslations("listingForm.photos");
  const accept = usePhotoAccept("image/jpeg,image/png,image/webp");
  const [uploading, setUploading] = useState(0);

  async function add(picked: File[]): Promise<void> {
    setUploading(picked.length);
    onBusyChange(true);
    const added: ListingPhoto[] = [];
    for (const file of picked) {
      try {
        const photo = await withoutHeic(file);
        const key = await uploadPhoto(photo);
        if (
          !photos.some((other) => other.key === key) &&
          !added.some((other) => other.key === key)
        ) {
          added.push({ key, src: URL.createObjectURL(photo) });
        }
      } catch (error) {
        const said = refusalOf(error);
        const reason = REFUSED.find((known) => known === said.reason);
        const most = Number(said.most);
        toast.error(t("uploadError", { name: file.name }), {
          description:
            reason &&
            t(`refused.${reason}`, { most: reason === "photo_size" ? most / MEGABYTE : most }),
        });
      }
      setUploading((left) => left - 1);
    }
    onBusyChange(false);
    onChange([...photos, ...added]);
  }

  return (
    <fieldset className="space-y-3">
      <legend className="text-sm font-medium">{t("legend")}</legend>
      <p className="text-sm text-muted">{t("hint")}</p>
      {photos.length > 0 ? (
        <ol className="grid grid-cols-3 gap-3">
          {photos.map((photo, index) => (
            <li key={photo.key} className="space-y-1 rounded-md border border-hairline p-2">
              {/* biome-ignore lint/performance/noImgElement: a signed or local address, which the Next optimizer cannot fetch. */}
              <img
                src={photo.src}
                alt={t("alt", { index: index + 1 })}
                className="aspect-[4/3] w-full rounded object-cover"
              />
              <div className="flex flex-wrap gap-1">
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  disabled={index === 0}
                  onClick={() => onChange(moved(photos, index, index - 1))}
                  aria-label={t("moveEarlier", { index: index + 1 })}
                >
                  ←
                </Button>
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  disabled={index === photos.length - 1}
                  onClick={() => onChange(moved(photos, index, index + 1))}
                  aria-label={t("moveLater", { index: index + 1 })}
                >
                  →
                </Button>
                {index === 0 ? (
                  <span className="inline-flex h-9 items-center px-3 font-semibold text-body-sm pointer-coarse:min-h-11">
                    {t("cover")}
                  </span>
                ) : (
                  <Button
                    type="button"
                    variant="ghost"
                    size="sm"
                    onClick={() => onChange(moved(photos, index, 0))}
                  >
                    {t("makeCover")}
                  </Button>
                )}
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  onClick={() => onChange(photos.filter((_, other) => other !== index))}
                  aria-label={t("remove", { index: index + 1 })}
                >
                  {t("removeShort")}
                </Button>
              </div>
            </li>
          ))}
        </ol>
      ) : null}
      <FileUpload
        accept={accept}
        multiple
        disabled={uploading > 0}
        onFiles={(files) => void add(files)}
      >
        {uploading > 0 ? t("uploading", { count: uploading }) : t("add")}
      </FileUpload>
    </fieldset>
  );
}
