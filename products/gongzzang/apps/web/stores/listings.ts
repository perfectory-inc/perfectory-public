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
}

export const useListingsStore = create<ListingsState>((set) => ({
  filters: DEFAULT_LISTING_FILTERS,
  setFilters: (next) => set({ filters: next }),
  patchFilters: (patch) => set((state) => ({ filters: applyFiltersPatch(state.filters, patch) })),
}));
