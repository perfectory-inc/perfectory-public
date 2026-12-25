"use client";
import { type FieldControl, Input, QueryState } from "@gongzzang/ui";
import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { debounce } from "es-toolkit";
import { useTranslations } from "next-intl";
import { type ReactNode, type Ref, useEffect, useId, useMemo, useRef, useState } from "react";
import {
  fetchPlace,
  fetchSearch,
  type HitTarget,
  lotTarget,
  nameTarget,
  placeTarget,
  type SearchResponse,
} from "@/lib/search/data-api";

/** How long typing must pause before the search is asked. */
const DEBOUNCE_MS = 150;
/** A letter still being typed after whole syllables ("가상ㄷ"). Initials alone ("ㄱㅅㄷ") are a search. */
const UNFINISHED = /[가-힣].*[ㄱ-ㅎㅏ-ㅣ]$/;
const GROUP_KINDS = ["complex", "region", "factory"] as const;

/** What a chosen result comes to: a panel to open or a point to move the map to. */
export type Found = Exclude<HitTarget, { place: string } | null>;

interface SearchBoxProps {
  onChoose: (found: Found, label: string) => void;
  /** Only the results that name a parcel, for a form: the box empties once one is chosen. */
  parcelsOnly?: boolean;
  placeholder: string;
  empty: string;
  /** The label, hint and error of the field the box is in; its placeholder names it otherwise. */
  control?: FieldControl;
  inputRef?: Ref<HTMLInputElement>;
}

/** The address and name search over the data API: the map's own, and a form's way to a parcel. */
export function SearchBox({
  onChoose,
  parcelsOnly = false,
  placeholder,
  empty,
  control,
  inputRef,
}: SearchBoxProps) {
  const t = useTranslations("listings.search");
  const box = useRef<HTMLDivElement>(null);
  const listId = useId();
  const [value, setValue] = useState("");
  const [query, setQuery] = useState("");
  const [open, setOpen] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);

  const settle = useMemo(
    () =>
      debounce((next: string) => {
        if (!UNFINISHED.test(next)) setQuery(next.trim());
      }, DEBOUNCE_MS),
    [],
  );
  useEffect(() => () => settle.cancel(), [settle]);

  // A press or a move of focus outside closes the results: a phone has no Escape.
  useEffect(() => {
    if (!open) return;
    const leave = (event: Event) => {
      if (!box.current?.contains(event.target as Node)) setOpen(false);
    };
    document.addEventListener("pointerdown", leave);
    document.addEventListener("focusin", leave);
    return () => {
      document.removeEventListener("pointerdown", leave);
      document.removeEventListener("focusin", leave);
    };
  }, [open]);

  const choose = async (target: HitTarget, label: string) => {
    setNotice(null);
    let next = target;
    if (next && "place" in next) {
      try {
        next = placeTarget(await fetchPlace(next.place));
      } catch {
        next = null;
      }
    }
    if (!next || "place" in next) return setNotice(t("unavailable"));
    setOpen(false);
    if (parcelsOnly) {
      setValue("");
      setQuery("");
    }
    onChoose(next, label);
  };

  const showList = open && query !== "";

  return (
    <div ref={box} className="relative w-full">
      <Input
        ref={inputRef}
        type="search"
        role="combobox"
        aria-expanded={showList}
        aria-controls={listId}
        value={value}
        onChange={(e) => {
          setValue(e.target.value);
          settle(e.target.value);
          setOpen(true);
        }}
        onFocus={() => setOpen(true)}
        onKeyDown={(e) => {
          if (e.key === "Escape") setOpen(false);
          // In a form, Enter would send the form.
          if (e.key === "Enter") e.preventDefault();
        }}
        placeholder={placeholder}
        {...(control ?? { "aria-label": placeholder })}
      />
      {showList ? (
        <div
          id={listId}
          className="absolute inset-x-0 top-full z-40 mt-1 max-h-96 overflow-y-auto rounded-md border border-hairline bg-canvas py-1 shadow-lg"
        >
          {notice ? <p className="px-3 py-2 text-sm">{notice}</p> : null}
          <Results
            query={query}
            parcelsOnly={parcelsOnly}
            empty={empty}
            onChoose={(target, label) => void choose(target, label)}
          />
        </div>
      ) : null}
    </div>
  );
}

/** The answer to `query`, the one before it kept until it comes. Gone with the list, so an emptied box starts clean. */
function Results({
  query,
  parcelsOnly,
  empty,
  onChoose,
}: {
  query: string;
  parcelsOnly: boolean;
  empty: string;
  onChoose: (target: HitTarget, label: string) => void;
}): ReactNode {
  const t = useTranslations("listings.search");
  const results = useQuery({
    queryKey: ["data-api-search", query],
    queryFn: ({ signal }) => fetchSearch(query, signal),
    placeholderData: keepPreviousData,
    select: parcelsOnly ? onlyParcels : undefined,
  });
  return (
    <QueryState
      read={results}
      failed={t("failed")}
      empty={empty}
      isEmpty={({ lots, groups }) => lots.length === 0 && groups.every((g) => g.hits.length === 0)}
      loading={t("loading")}
      className="px-3 py-2"
    >
      {(found) => (
        <>
          {lotGroups(found).map(({ matched, lots }) =>
            lots.length > 0 ? (
              <ResultGroup
                key={matched}
                title={t(matched === "exact" ? "group.lot" : "group.lotSimilar")}
              >
                {lots.map((lot) => (
                  <ResultButton
                    key={lot.pnu}
                    label={lot.label}
                    onClick={() => onChoose(lotTarget(lot), lot.label)}
                  />
                ))}
              </ResultGroup>
            ) : null,
          )}
          {found.groups
            .filter((group) => group.hits.length > 0)
            .map((group) => (
              <ResultGroup
                key={group.kind}
                title={
                  (GROUP_KINDS as readonly string[]).includes(group.kind)
                    ? t(`group.${group.kind as (typeof GROUP_KINDS)[number]}`)
                    : group.kind
                }
              >
                {group.hits.map((hit) => (
                  <ResultButton
                    key={hit.name_id}
                    label={hit.display_name}
                    onClick={() => onChoose(nameTarget(hit), hit.display_name)}
                  />
                ))}
              </ResultGroup>
            ))}
        </>
      )}
    </QueryState>
  );
}

/** The lots, and the names that stand on a place (a factory's company). */
const onlyParcels = ({ lots, groups, ...rest }: SearchResponse): SearchResponse => ({
  ...rest,
  lots,
  groups: groups.map((group) => ({
    ...group,
    hits: group.hits.filter((hit) => "place" in (nameTarget(hit) ?? {})),
  })),
});

/** The answer apart from the near candidates the API offers under the regions typed. */
const lotGroups = ({ lots }: SearchResponse) =>
  (["exact", "similar"] as const).map((matched) => ({
    matched,
    lots: lots.filter((lot) => lot.matched === matched),
  }));

function ResultGroup({ title, children }: { title: string; children: React.ReactNode }) {
  return (
    <section>
      <h3 className="px-3 pt-2 text-xs text-muted">{title}</h3>
      <ul>{children}</ul>
    </section>
  );
}

function ResultButton({ label, onClick }: { label: string; onClick: () => void }) {
  return (
    <li>
      <button
        type="button"
        onClick={onClick}
        className="min-h-11 w-full px-3 py-2 text-left text-body-sm text-ink hover:bg-surface-soft"
      >
        {label}
      </button>
    </li>
  );
}
