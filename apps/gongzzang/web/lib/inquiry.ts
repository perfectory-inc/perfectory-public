"use client";

import { createContext, useContext } from "react";

const Address = createContext<string | undefined>(undefined);

/** 문의를 받는 이메일 주소(서버의 `INQUIRY_ADDRESS`)를 화면 전체에 줘요. 받을 준비가 안 됐으면 없어요. */
export const InquiryAddress = Address.Provider;

/** 문의를 받는 주소. 없으면 화면은 문의하기를 그리지 않아요. */
export const useInquiryAddress = (): string | undefined => useContext(Address);
