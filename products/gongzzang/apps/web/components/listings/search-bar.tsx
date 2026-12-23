"use client";
import { Input, QueryState } from "@gongzzang/ui";
import { useQuery } from "@tanstack/react-query";
import { debounce } from "es-toolkit";
import { useTranslations } from "next-intl";
import { useEffect, useId, useMemo, useState } from "react";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import {
  DATA_API_SERVING,
  fetchPlace,
  fetchSearch,
  type HitTarget,
  lotTarget,
  nameTarget,
  placeTarget,
} from "@/lib/search/data-api";
import { useListingsStore } from "@/stores/listings";

/** How long typing must pause before the search is asked (as the complex search box). */
const DEBOUNCE_MS = 300;
const GROUP_KINDS = ["complex", "region", "factory"] as const;

/** The search box: hidden until the data API runs, since nothing else answers it. */
export function SearchBar() {
  return DATA_API_SERVING ? <DataApiSearch /> : null;
}

function DataApiSearch() {
  const t = useTranslations("listings.search");
  const listId = useId();
  const [value, setValue] = useState("");
  const [query, setQuery] = useState("");
  const [open, setOpen] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const { push } = usePanelStack();
  const focusMap = useListingsStore((state) => state.focusMap);

  const settle = useMemo(() => debounce((next: string) => setQuery(next.trim()), DEBOUNCE_MS), []);
  useEffect(() => () => settle.cancel(), [settle]);

  const results = useQuery({
    queryKey: ["data-api-search", query],
    queryFn: ({ signal }) => fetchSearch(query, signal),
    enabled: query !== "",
  });

  const choose = async (target: HitTarget) => {
    setNotice(null);
    let next = target;
    if (next && "place" in next) {
      try {
        next = placeTarget(await fetchPlace(next.place));
      } catch {
        next = null;
      }
    }
    if (!next) return setNotice(t("unavailable"));
    setOpen(false);
    if ("panel" in next) push(next.panel);
    else if ("focus" in next) focusMap(next.focus);
  };

  const showList = open && query !== "";

  return (
    <div className="relative w-full">
      <Input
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
        }}
        placeholder={t("placeholder")}
        aria-label={t("placeholder")}
      />
      {showList ? (
        <div
          id={listId}
          className="absolute inset-x-0 top-full z-40 mt-1 max-h-96 overflow-y-auto rounded-md border border-hairline bg-canvas py-1 shadow-lg"
        >
          {notice ? <p className="px-3 py-2 text-sm">{notice}</p> : null}
          <QueryState
            read={results}
            failed={t("failed")}
            empty={t("empty")}
            isEmpty={({ lots, groups }) =>
              lots.length === 0 && groups.every((g) => g.hits.length === 0)
            }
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
                          onClick={() => void choose(lotTarget(lot))}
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
                          onClick={() => void choose(nameTarget(hit))}
                        />
                      ))}
                    </ResultGroup>
                  ))}
              </>
            )}
          </QueryState>
        </div>
      ) : null}
    </div>
  );
}

/** The answer apart from the near candidates the API offers under the regions typed. */
const lotGroups = ({ lots }: Awaited<ReturnType<typeof fetchSearch>>) =>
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
