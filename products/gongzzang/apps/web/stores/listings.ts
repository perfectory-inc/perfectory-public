"use client";
import { create } from "zustand";
import {
  applyFiltersPatch,
  DEFAULT_LISTING_FILTERS,
  type ListingFilters,
  type ListingFiltersPatch,
} from "@/lib/listings/filters";

interface ListingsState {
  filters: ListingFilters;
  setFilters: (next: ListingFilters) => void;
  patchFilters: (patch: ListingFiltersPatch) => void;
  /** Where the search last asked the map to go; the map moves there each time it changes. */
  mapFocus: { lat: number; lon: number } | null;
  focusMap: (at: { lat: number; lon: number }) => void;
}

export const useListingsStore = create<ListingsState>((set) => ({
  filters: DEFAULT_LISTING_FILTERS,
  setFilters: (next) => set({ filters: next }),
  patchFilters: (patch) => set((state) => ({ filters: applyFiltersPatch(state.filters, patch) })),
  mapFocus: null,
  focusMap: (at) => set({ mapFocus: { ...at } }),
}));
