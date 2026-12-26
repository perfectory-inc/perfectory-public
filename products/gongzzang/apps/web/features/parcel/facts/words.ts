import type buildingPermits from "./building-permits/ko.json";
import type buildings from "./buildings/ko.json";
import type courtAuction from "./court-auction/ko.json";
import type demolitions from "./demolitions/ko.json";
import type energy from "./energy/ko.json";
import type factories from "./factories/ko.json";
import type land from "./land/ko.json";
import type listings from "./listings/ko.json";
import type nearby from "./nearby/ko.json";
import type publicAuction from "./public-auction/ko.json";
import type realTransaction from "./real-transaction/ko.json";
import type registerMasters from "./register-masters/ko.json";
import type rules from "./rules/ko.json";
import type subParcels from "./sub-parcels/ko.json";

/** `parcel.<자료>` 로 읽는 글의 형. 빠진 자료는 그 글을 읽는 곳에서 형 검사에 걸려요. */
export type ParcelWords = {
  buildingPermits: typeof buildingPermits;
  buildings: typeof buildings;
  courtAuction: typeof courtAuction;
  demolitions: typeof demolitions;
  energy: typeof energy;
  factories: typeof factories;
  land: typeof land;
  listings: typeof listings;
  nearby: typeof nearby;
  publicAuction: typeof publicAuction;
  realTransaction: typeof realTransaction;
  registerMasters: typeof registerMasters;
  rules: typeof rules;
  subParcels: typeof subParcels;
};
