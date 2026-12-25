"use client";
import { create } from "zustand";

/** 방금 접수된 찾기 의뢰의 번호. 이 창에서 목록 맨 위에 한 번 알려요. */
export const useTold = create<{ readonly deal: string | null }>(() => ({ deal: null }));
