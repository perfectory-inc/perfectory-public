"use client";

import { IconButton } from "@perfectory/ui";
import { useTranslations } from "next-intl";
import { useEffect, useRef, useState } from "react";
import type { GridPhoto } from "@/components/media/photo-grid";
import { StoredImage } from "@/components/media/stored-image";
import type { MediaStore, StoredFile } from "@/lib/media/photo-src";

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
        <Viewer {...{ store, photos, name, at }} onClose={() => setAt(undefined)} />
      )}
    </>
  );
}

/** 화면을 다 쓰는 사진. 휴대폰은 옆으로 밀고, PC 는 화살표 단추나 방향키로 넘겨요. */
function Viewer({
  store,
  photos,
  name,
  at,
  onClose,
}: {
  store: MediaStore;
  photos: readonly GridPhoto[];
  name: string;
  at: number;
  onClose: () => void;
}) {
  const t = useTranslations("find.photos");
  const box = useRef<HTMLDialogElement>(null);
  const row = useRef<HTMLDivElement>(null);
  const [now, setNow] = useState(at);
  const go = (to: number, behavior: ScrollBehavior = "auto") =>
    row.current?.scrollTo({ left: to * row.current.clientWidth, behavior });
  // biome-ignore lint/correctness/useExhaustiveDependencies: 열릴 때 한 번, 고른 사진으로.
  useEffect(() => {
    box.current?.showModal();
    go(at, "instant");
  }, []);
  const onKeyDown = (event: React.KeyboardEvent) => {
    const by = { ArrowLeft: -1, ArrowRight: 1 }[event.key];
    if (by) {
      event.preventDefault();
      go(Math.min(photos.length - 1, Math.max(0, now + by)));
    } else if (event.key === "Escape") {
      // 뒤의 판까지 닫히지 않게 여기서 끝내요.
      event.preventDefault();
      onClose();
    }
  };
  return (
    <dialog
      ref={box}
      aria-label={name}
      className="viewer"
      onKeyDown={onKeyDown}
      onClose={onClose}
      onCancel={onClose}
    >
      <header className="viewer__head">
        <span aria-live="polite">
          {t("place", { number: now + 1, count: photos.length })}
          {photos[now]?.title && <span className="viewer__title">{photos[now].title}</span>}
        </span>
        <IconButton icon="close" label={t("close")} onPress={onClose} />
      </header>
      <div className="viewer__body">
        <div
          ref={row}
          className="viewer__row"
          onScroll={({ currentTarget: { scrollLeft, clientWidth } }) =>
            setNow(Math.round(scrollLeft / clientWidth))
          }
        >
          {photos.map((photo, order) => (
            // biome-ignore lint/suspicious/noArrayIndexKey: 같은 사진이 두 번 올 수 있다. 순서가 그 사진이다.
            <div key={order} className="viewer__one">
              <StoredImage
                store={store}
                photo={photo}
                alt={photo.title ?? t("one", { name, number: order + 1 })}
                sizes="100vw"
                className="viewer__image"
              />
            </div>
          ))}
        </div>
        {now > 0 && (
          <div className="viewer__go">
            <IconButton
              icon="back"
              label={t("before")}
              size="l"
              variant="float"
              onPress={() => go(now - 1)}
            />
          </div>
        )}
        {now < photos.length - 1 && (
          <div className="viewer__go viewer__go--next">
            <IconButton
              icon="right"
              label={t("next")}
              size="l"
              variant="float"
              onPress={() => go(now + 1)}
            />
          </div>
        )}
      </div>
    </dialog>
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
