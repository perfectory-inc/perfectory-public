"use client";

/**
 * A listing's photos in the order they show: add several at once, move one, make one the cover (the first), remove one.
 *
 * Each file is uploaded as soon as it is picked (lib/listings/photos.ts); the list holds only confirmed keys, so the
 * form never sends a photo the store does not have. `src` is what the browser shows: the file itself for a new photo,
 * the platform's short-lived signed address for one the listing already had.
 */

import { Button } from "@gongzzang/ui";
import { useTranslations } from "next-intl";
import { useState } from "react";
import { toast } from "sonner";

import { uploadPhoto } from "@/lib/listings/photos";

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
  const [uploading, setUploading] = useState(0);

  async function add(files: FileList | null): Promise<void> {
    const picked = Array.from(files ?? []);
    if (picked.length === 0) return;
    setUploading(picked.length);
    onBusyChange(true);
    const added: ListingPhoto[] = [];
    for (const file of picked) {
      try {
        const key = await uploadPhoto(file);
        if (
          !photos.some((photo) => photo.key === key) &&
          !added.some((photo) => photo.key === key)
        ) {
          added.push({ key, src: URL.createObjectURL(file) });
        }
      } catch {
        toast.error(t("uploadError", { name: file.name }));
      }
      setUploading((left) => left - 1);
    }
    onBusyChange(false);
    onChange([...photos, ...added]);
  }

  return (
    <fieldset className="space-y-3">
      <legend className="text-sm font-medium">{t("legend")}</legend>
      <p className="text-sm text-[var(--color-muted)]">{t("hint")}</p>
      {photos.length > 0 ? (
        <ol className="grid grid-cols-3 gap-3">
          {photos.map((photo, index) => (
            <li
              key={photo.key}
              className="space-y-1 rounded-[var(--radius-md)] border border-[var(--color-hairline)] p-2"
            >
              {/* biome-ignore lint/performance/noImgElement: a signed or local address, which the Next optimizer cannot fetch. */}
              <img
                src={photo.src}
                alt={t("alt", { index: index + 1 })}
                className="aspect-[4/3] w-full rounded object-cover"
              />
              {index === 0 ? <p className="text-xs font-semibold">{t("cover")}</p> : null}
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
                {index > 0 ? (
                  <Button
                    type="button"
                    variant="ghost"
                    size="sm"
                    onClick={() => onChange(moved(photos, index, 0))}
                  >
                    {t("makeCover")}
                  </Button>
                ) : null}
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
      <label className="inline-block cursor-pointer text-sm underline">
        {uploading > 0 ? t("uploading", { count: uploading }) : t("add")}
        <input
          type="file"
          accept="image/jpeg,image/png,image/webp"
          multiple
          className="sr-only"
          disabled={uploading > 0}
          onChange={(event) => {
            void add(event.target.files);
            event.target.value = "";
          }}
        />
      </label>
    </fieldset>
  );
}
