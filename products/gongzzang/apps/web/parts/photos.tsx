"use client";

import { PhotoViewer } from "@perfectory/ui";
import { useState } from "react";
import findCardWords from "@/lib/i18n/messages/find-card.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import type { GridPhoto, MediaStore, StoredFile } from "@/lib/media/photo-src";
import { StoredImage } from "./stored-image";

const useTranslations = translationsFrom(findCardWords);

/** 판 맨 위에 보이는 사진의 수. */
const SHOWN = 3;

/** 상세 맨 위의 사진. 누르면 크게 보고, 옆으로 넘겨요. */
export function Photos({
  store,
  photos,
  name,
}: {
  store: MediaStore;
  photos: readonly GridPhoto[];
  /** 무엇의 사진인지. */
  name: string;
}): React.ReactElement | null {
  const t = useTranslations("find.photos");
  const [at, setAt] = useState<number>();
  if (photos.length === 0) return null;
  const shown = photos.slice(0, SHOWN);
  return (
    <>
      <div className={`photos photos--of-${shown.length}`}>
        {shown.map((photo, order) => (
          <button
            // biome-ignore lint/suspicious/noArrayIndexKey: 같은 사진이 두 번 올 수 있다. 순서가 그 사진이다.
            key={order}
            type="button"
            className={order === 0 ? "photos__one photos__one--first" : "photos__one"}
            aria-label={t("open", { name, number: order + 1 })}
            onClick={() => setAt(order)}
          >
            <StoredImage
              store={store}
              photo={photo}
              alt=""
              sizes="(max-width: 1023px) 100vw, 290px"
              className="photos__image"
            />
          </button>
        ))}
        {photos.length > 1 && (
          <button type="button" className="photos__all" onClick={() => setAt(0)}>
            {t("all", { count: photos.length })}
          </button>
        )}
      </div>
      {at !== undefined && (
        <PhotoViewer
          label={name}
          at={at}
          onClose={() => setAt(undefined)}
          photos={photos.map((photo, order) => ({
            title: photo.title,
            show: () => (
              <StoredImage
                store={store}
                photo={photo}
                alt={photo.title ?? t("one", { name, number: order + 1 })}
                sizes="100vw"
              />
            ),
          }))}
        />
      )}
    </>
  );
}

/** 목록의 한 줄 옆에 놓는 작은 사진. 카드에서는 `card`: 조금 더 커요. */
export function Thumb({
  store,
  photo,
  card = false,
}: {
  store: MediaStore;
  photo: StoredFile;
  card?: boolean;
}): React.ReactElement {
  return (
    <div className={card ? "thumb thumb--card" : "thumb"}>
      <StoredImage
        store={store}
        photo={photo}
        alt=""
        sizes={card ? "96px" : "72px"}
        className="photos__image"
      />
    </div>
  );
}

/** 아직 공개되지 않은 사진을 `Thumb` 자리에: 올린 사람만 보는 주소라 줄인 크기가 없어요. */
export function OwnThumb({ src }: { src: string }): React.ReactElement {
  return (
    <div className="thumb thumb--card">
      {/* biome-ignore lint/performance/noImgElement: 서명된 주소나 이 창 안의 그림은 Next 가 가져올 수 없어요. */}
      <img src={src} alt="" className="photos__image" />
    </div>
  );
}
