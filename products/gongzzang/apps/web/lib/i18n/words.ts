import { listings } from "@/lib/listings/words";
import common from "./ko.json";
import business from "./messages/business.ko.json";
import deals from "./messages/deals.ko.json";
import find from "./messages/find.ko.json";
import frame from "./messages/frame.ko.json";
import gate from "./messages/gate.ko.json";
import kept from "./messages/kept.ko.json";
import leads from "./messages/leads.ko.json";
import legal from "./messages/legal.ko.json";
import me from "./messages/me.ko.json";
import notifications from "./messages/notifications.ko.json";
import sell from "./messages/sell.ko.json";
import talks from "./messages/talks.ko.json";

/** 화면의 글 전부. 필지 자료의 글은 그 자료의 폴더에 있어요(`FactWords`). */
export const words = {
  ...common,
  ...business,
  ...deals,
  ...find,
  ...frame,
  ...gate,
  ...kept,
  ...leads,
  ...legal,
  listings,
  ...me,
  ...notifications,
  ...sell,
  ...talks,
};
