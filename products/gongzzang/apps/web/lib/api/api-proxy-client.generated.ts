// Generated from contracts/traffic-auth-policy-registry.v1.json.
// Run `cargo run -p gongzzang-api --bin generate-traffic-auth-policy` after editing the registry.

import type { Options as KyOptions } from "ky";
import { api } from "@/lib/api";

export type ApiProxyRequestOptions = Omit<KyOptions, "prefixUrl" | "method">;
export type ApiProxyJsonRequestOptions = Omit<
  KyOptions,
  "prefixUrl" | "method" | "body" | "json"
> & {
  readonly json?: unknown;
};

function encodePathParam(value: string): string {
  return encodeURIComponent(value);
}

function toJsonRequestOptions(options?: ApiProxyJsonRequestOptions): KyOptions | undefined {
  if (options === undefined) {
    return undefined;
  }
  const { json, ...rest } = options;
  if (json === undefined) {
    return rest;
  }
  return { ...rest, json };
}

export const API_PROXY_CLIENT_OPERATIONS = {
  listingsCollectionCreate: {
    sourcePolicyId: "gongzzang.api_proxy.listings_collection_create",
    targetPath: "listings",
    methods: ["POST"],
  },
  listingEdit: {
    sourcePolicyId: "gongzzang.api_proxy.listing_edit",
    targetPath: "listings/:id",
    methods: ["PUT"],
  },
  listingNewest: {
    sourcePolicyId: "gongzzang.api_proxy.listing_newest",
    targetPath: "listings/:id/newest",
    methods: ["GET"],
  },
  listingsCollectionRead: {
    sourcePolicyId: "gongzzang.api_proxy.listings_collection_read",
    targetPath: "listings",
    methods: ["GET"],
  },
  listingTile: {
    sourcePolicyId: "gongzzang.api_proxy.listing_tile",
    targetPath: "listings/tiles/:z/:x/:y",
    methods: ["GET"],
  },
  listingRead: {
    sourcePolicyId: "gongzzang.api_proxy.listing_read",
    targetPath: "listings/:id",
    methods: ["GET"],
  },
  listingShownPhotos: {
    sourcePolicyId: "gongzzang.api_proxy.listing_shown_photos",
    targetPath: "listings/:id/photos",
    methods: ["GET"],
  },
  listingReport: {
    sourcePolicyId: "gongzzang.api_proxy.listing_report",
    targetPath: "listings/:id/reports",
    methods: ["POST"],
  },
  listingPhotoUpload: {
    sourcePolicyId: "gongzzang.api_proxy.listing_photo_upload",
    targetPath: "listings/photos",
    methods: ["POST"],
  },
  listingPhotoConfirm: {
    sourcePolicyId: "gongzzang.api_proxy.listing_photo_confirm",
    targetPath: "listings/photos/:upload_id",
    methods: ["POST"],
  },
  listingMine: {
    sourcePolicyId: "gongzzang.api_proxy.listing_mine",
    targetPath: "listings/mine",
    methods: ["GET"],
  },
  listingAct: {
    sourcePolicyId: "gongzzang.api_proxy.listing_act",
    targetPath: "listings/:id",
    methods: ["POST"],
  },
  listingBookmark: {
    sourcePolicyId: "gongzzang.api_proxy.listing_bookmark",
    targetPath: "listings/:id/bookmark",
    methods: ["POST", "DELETE"],
  },
  notificationsList: {
    sourcePolicyId: "gongzzang.api_proxy.notifications_list",
    targetPath: "me/notifications",
    methods: ["GET"],
  },
  notificationsUnreadCount: {
    sourcePolicyId: "gongzzang.api_proxy.notifications_unread_count",
    targetPath: "me/notifications/unread-count",
    methods: ["GET"],
  },
  notificationMarkRead: {
    sourcePolicyId: "gongzzang.api_proxy.notification_mark_read",
    targetPath: "me/notifications/:id/read",
    methods: ["PATCH"],
  },
  notificationsMarkAllRead: {
    sourcePolicyId: "gongzzang.api_proxy.notifications_mark_all_read",
    targetPath: "me/notifications/mark-all-read",
    methods: ["POST"],
  },
  myBookmarks: {
    sourcePolicyId: "gongzzang.api_proxy.my_bookmarks",
    targetPath: "me/bookmarks",
    methods: ["GET"],
  },
  myBrokerages: {
    sourcePolicyId: "gongzzang.api_proxy.my_brokerages",
    targetPath: "me/brokerages",
    methods: ["GET"],
  },
  brokerageClaim: {
    sourcePolicyId: "gongzzang.api_proxy.brokerage_claim",
    targetPath: "me/brokerages",
    methods: ["POST"],
  },
  myBusinesses: {
    sourcePolicyId: "gongzzang.api_proxy.my_businesses",
    targetPath: "me/businesses",
    methods: ["GET"],
  },
  businessClaim: {
    sourcePolicyId: "gongzzang.api_proxy.business_claim",
    targetPath: "me/businesses",
    methods: ["POST"],
  },
  businessCertificate: {
    sourcePolicyId: "gongzzang.api_proxy.business_certificate",
    targetPath: "me/business-certificates",
    methods: ["POST"],
  },
  businessDocument: {
    sourcePolicyId: "gongzzang.api_proxy.business_document",
    targetPath: "me/business-documents",
    methods: ["POST"],
  },
  identityVerification: {
    sourcePolicyId: "gongzzang.api_proxy.identity_verification",
    targetPath: "me/identity-verifications",
    methods: ["POST"],
  },
  membership: {
    sourcePolicyId: "gongzzang.api_proxy.membership",
    targetPath: "me/membership",
    methods: ["GET"],
  },
  signUp: {
    sourcePolicyId: "gongzzang.api_proxy.sign_up",
    targetPath: "me/sign-up",
    methods: ["POST"],
  },
  identityRecord: {
    sourcePolicyId: "gongzzang.api_proxy.identity_record",
    targetPath: "me/identity",
    methods: ["POST"],
  },
  consents: {
    sourcePolicyId: "gongzzang.api_proxy.consents",
    targetPath: "me/consents",
    methods: ["GET"],
  },
  consentsAnswer: {
    sourcePolicyId: "gongzzang.api_proxy.consents_answer",
    targetPath: "me/consents",
    methods: ["POST"],
  },
  brokerageInvite: {
    sourcePolicyId: "gongzzang.api_proxy.brokerage_invite",
    targetPath: "me/brokerages/:brokerage_id/invite",
    methods: ["GET"],
  },
  brokerageInviteRemake: {
    sourcePolicyId: "gongzzang.api_proxy.brokerage_invite_remake",
    targetPath: "me/brokerages/:brokerage_id/invite",
    methods: ["POST"],
  },
  invitedBrokerage: {
    sourcePolicyId: "gongzzang.api_proxy.invited_brokerage",
    targetPath: "me/brokerage-invites/:code",
    methods: ["GET"],
  },
  brokerageJoin: {
    sourcePolicyId: "gongzzang.api_proxy.brokerage_join",
    targetPath: "me/brokerage-invites/:code/join",
    methods: ["POST"],
  },
  officeMembers: {
    sourcePolicyId: "gongzzang.api_proxy.office_members",
    targetPath: "me/brokerages/:brokerage_id/members",
    methods: ["GET"],
  },
  officeMemberRole: {
    sourcePolicyId: "gongzzang.api_proxy.office_member_role",
    targetPath: "me/brokerages/:brokerage_id/members/:member_id",
    methods: ["POST"],
  },
  officeMemberRemove: {
    sourcePolicyId: "gongzzang.api_proxy.office_member_remove",
    targetPath: "me/brokerages/:brokerage_id/members/:member_id/remove",
    methods: ["POST"],
  },
} as const;

export const apiProxyClient = {
  listingsCollectionCreate: {
    post: (options?: ApiProxyJsonRequestOptions) =>
      api.post("listings", toJsonRequestOptions(options)),
    postJson: <T>(options?: ApiProxyJsonRequestOptions) =>
      api.post("listings", toJsonRequestOptions(options)).json<T>(),
  },
  listingEdit: {
    put: (params: { readonly id: string }, options?: ApiProxyJsonRequestOptions) =>
      api.put(`listings/${encodePathParam(params.id)}`, toJsonRequestOptions(options)),
    putJson: <T>(params: { readonly id: string }, options?: ApiProxyJsonRequestOptions) =>
      api.put(`listings/${encodePathParam(params.id)}`, toJsonRequestOptions(options)).json<T>(),
  },
  listingNewest: {
    get: (params: { readonly id: string }, options?: ApiProxyRequestOptions) =>
      api.get(`listings/${encodePathParam(params.id)}/newest`, options),
    getJson: <T>(params: { readonly id: string }, options?: ApiProxyRequestOptions) =>
      api.get(`listings/${encodePathParam(params.id)}/newest`, options).json<T>(),
  },
  listingsCollectionRead: {
    get: (options?: ApiProxyRequestOptions) => api.get("listings", options),
    getJson: <T>(options?: ApiProxyRequestOptions) => api.get("listings", options).json<T>(),
  },
  listingTile: {
    get: (
      params: { readonly z: string; readonly x: string; readonly y: string },
      options?: ApiProxyRequestOptions,
    ) =>
      api.get(
        `listings/tiles/${encodePathParam(params.z)}/${encodePathParam(params.x)}/${encodePathParam(params.y)}`,
        options,
      ),
    getJson: <T>(
      params: { readonly z: string; readonly x: string; readonly y: string },
      options?: ApiProxyRequestOptions,
    ) =>
      api
        .get(
          `listings/tiles/${encodePathParam(params.z)}/${encodePathParam(params.x)}/${encodePathParam(params.y)}`,
          options,
        )
        .json<T>(),
  },
  listingRead: {
    get: (params: { readonly id: string }, options?: ApiProxyRequestOptions) =>
      api.get(`listings/${encodePathParam(params.id)}`, options),
    getJson: <T>(params: { readonly id: string }, options?: ApiProxyRequestOptions) =>
      api.get(`listings/${encodePathParam(params.id)}`, options).json<T>(),
  },
  listingShownPhotos: {
    get: (params: { readonly id: string }, options?: ApiProxyRequestOptions) =>
      api.get(`listings/${encodePathParam(params.id)}/photos`, options),
    getJson: <T>(params: { readonly id: string }, options?: ApiProxyRequestOptions) =>
      api.get(`listings/${encodePathParam(params.id)}/photos`, options).json<T>(),
  },
  listingReport: {
    post: (params: { readonly id: string }, options?: ApiProxyJsonRequestOptions) =>
      api.post(`listings/${encodePathParam(params.id)}/reports`, toJsonRequestOptions(options)),
    postJson: <T>(params: { readonly id: string }, options?: ApiProxyJsonRequestOptions) =>
      api
        .post(`listings/${encodePathParam(params.id)}/reports`, toJsonRequestOptions(options))
        .json<T>(),
  },
  listingPhotoUpload: {
    post: (options?: ApiProxyJsonRequestOptions) =>
      api.post("listings/photos", toJsonRequestOptions(options)),
    postJson: <T>(options?: ApiProxyJsonRequestOptions) =>
      api.post("listings/photos", toJsonRequestOptions(options)).json<T>(),
  },
  listingPhotoConfirm: {
    post: (params: { readonly upload_id: string }, options?: ApiProxyJsonRequestOptions) =>
      api.post(
        `listings/photos/${encodePathParam(params.upload_id)}`,
        toJsonRequestOptions(options),
      ),
    postJson: <T>(params: { readonly upload_id: string }, options?: ApiProxyJsonRequestOptions) =>
      api
        .post(`listings/photos/${encodePathParam(params.upload_id)}`, toJsonRequestOptions(options))
        .json<T>(),
  },
  listingMine: {
    get: (options?: ApiProxyRequestOptions) => api.get("listings/mine", options),
    getJson: <T>(options?: ApiProxyRequestOptions) => api.get("listings/mine", options).json<T>(),
  },
  listingAct: {
    post: (params: { readonly id: string }, options?: ApiProxyJsonRequestOptions) =>
      api.post(`listings/${encodePathParam(params.id)}`, toJsonRequestOptions(options)),
    postJson: <T>(params: { readonly id: string }, options?: ApiProxyJsonRequestOptions) =>
      api.post(`listings/${encodePathParam(params.id)}`, toJsonRequestOptions(options)).json<T>(),
  },
  listingBookmark: {
    post: (params: { readonly id: string }, options?: ApiProxyJsonRequestOptions) =>
      api.post(`listings/${encodePathParam(params.id)}/bookmark`, toJsonRequestOptions(options)),
    postJson: <T>(params: { readonly id: string }, options?: ApiProxyJsonRequestOptions) =>
      api
        .post(`listings/${encodePathParam(params.id)}/bookmark`, toJsonRequestOptions(options))
        .json<T>(),
    delete: (params: { readonly id: string }, options?: ApiProxyRequestOptions) =>
      api.delete(`listings/${encodePathParam(params.id)}/bookmark`, options),
    deleteJson: <T>(params: { readonly id: string }, options?: ApiProxyRequestOptions) =>
      api.delete(`listings/${encodePathParam(params.id)}/bookmark`, options).json<T>(),
  },
  notificationsList: {
    get: (options?: ApiProxyRequestOptions) => api.get("me/notifications", options),
    getJson: <T>(options?: ApiProxyRequestOptions) =>
      api.get("me/notifications", options).json<T>(),
  },
  notificationsUnreadCount: {
    get: (options?: ApiProxyRequestOptions) => api.get("me/notifications/unread-count", options),
    getJson: <T>(options?: ApiProxyRequestOptions) =>
      api.get("me/notifications/unread-count", options).json<T>(),
  },
  notificationMarkRead: {
    patch: (params: { readonly id: string }, options?: ApiProxyJsonRequestOptions) =>
      api.patch(
        `me/notifications/${encodePathParam(params.id)}/read`,
        toJsonRequestOptions(options),
      ),
    patchJson: <T>(params: { readonly id: string }, options?: ApiProxyJsonRequestOptions) =>
      api
        .patch(`me/notifications/${encodePathParam(params.id)}/read`, toJsonRequestOptions(options))
        .json<T>(),
  },
  notificationsMarkAllRead: {
    post: (options?: ApiProxyJsonRequestOptions) =>
      api.post("me/notifications/mark-all-read", toJsonRequestOptions(options)),
    postJson: <T>(options?: ApiProxyJsonRequestOptions) =>
      api.post("me/notifications/mark-all-read", toJsonRequestOptions(options)).json<T>(),
  },
  myBookmarks: {
    get: (options?: ApiProxyRequestOptions) => api.get("me/bookmarks", options),
    getJson: <T>(options?: ApiProxyRequestOptions) => api.get("me/bookmarks", options).json<T>(),
  },
  myBrokerages: {
    get: (options?: ApiProxyRequestOptions) => api.get("me/brokerages", options),
    getJson: <T>(options?: ApiProxyRequestOptions) => api.get("me/brokerages", options).json<T>(),
  },
  brokerageClaim: {
    post: (options?: ApiProxyJsonRequestOptions) =>
      api.post("me/brokerages", toJsonRequestOptions(options)),
    postJson: <T>(options?: ApiProxyJsonRequestOptions) =>
      api.post("me/brokerages", toJsonRequestOptions(options)).json<T>(),
  },
  myBusinesses: {
    get: (options?: ApiProxyRequestOptions) => api.get("me/businesses", options),
    getJson: <T>(options?: ApiProxyRequestOptions) => api.get("me/businesses", options).json<T>(),
  },
  businessClaim: {
    post: (options?: ApiProxyJsonRequestOptions) =>
      api.post("me/businesses", toJsonRequestOptions(options)),
    postJson: <T>(options?: ApiProxyJsonRequestOptions) =>
      api.post("me/businesses", toJsonRequestOptions(options)).json<T>(),
  },
  businessCertificate: {
    post: (options?: ApiProxyJsonRequestOptions) =>
      api.post("me/business-certificates", toJsonRequestOptions(options)),
    postJson: <T>(options?: ApiProxyJsonRequestOptions) =>
      api.post("me/business-certificates", toJsonRequestOptions(options)).json<T>(),
  },
  businessDocument: {
    post: (options?: ApiProxyJsonRequestOptions) =>
      api.post("me/business-documents", toJsonRequestOptions(options)),
    postJson: <T>(options?: ApiProxyJsonRequestOptions) =>
      api.post("me/business-documents", toJsonRequestOptions(options)).json<T>(),
  },
  identityVerification: {
    post: (options?: ApiProxyJsonRequestOptions) =>
      api.post("me/identity-verifications", toJsonRequestOptions(options)),
    postJson: <T>(options?: ApiProxyJsonRequestOptions) =>
      api.post("me/identity-verifications", toJsonRequestOptions(options)).json<T>(),
  },
  membership: {
    get: (options?: ApiProxyRequestOptions) => api.get("me/membership", options),
    getJson: <T>(options?: ApiProxyRequestOptions) => api.get("me/membership", options).json<T>(),
  },
  signUp: {
    post: (options?: ApiProxyJsonRequestOptions) =>
      api.post("me/sign-up", toJsonRequestOptions(options)),
    postJson: <T>(options?: ApiProxyJsonRequestOptions) =>
      api.post("me/sign-up", toJsonRequestOptions(options)).json<T>(),
  },
  identityRecord: {
    post: (options?: ApiProxyJsonRequestOptions) =>
      api.post("me/identity", toJsonRequestOptions(options)),
    postJson: <T>(options?: ApiProxyJsonRequestOptions) =>
      api.post("me/identity", toJsonRequestOptions(options)).json<T>(),
  },
  consents: {
    get: (options?: ApiProxyRequestOptions) => api.get("me/consents", options),
    getJson: <T>(options?: ApiProxyRequestOptions) => api.get("me/consents", options).json<T>(),
  },
  consentsAnswer: {
    post: (options?: ApiProxyJsonRequestOptions) =>
      api.post("me/consents", toJsonRequestOptions(options)),
    postJson: <T>(options?: ApiProxyJsonRequestOptions) =>
      api.post("me/consents", toJsonRequestOptions(options)).json<T>(),
  },
  brokerageInvite: {
    get: (params: { readonly brokerage_id: string }, options?: ApiProxyRequestOptions) =>
      api.get(`me/brokerages/${encodePathParam(params.brokerage_id)}/invite`, options),
    getJson: <T>(params: { readonly brokerage_id: string }, options?: ApiProxyRequestOptions) =>
      api.get(`me/brokerages/${encodePathParam(params.brokerage_id)}/invite`, options).json<T>(),
  },
  brokerageInviteRemake: {
    post: (params: { readonly brokerage_id: string }, options?: ApiProxyJsonRequestOptions) =>
      api.post(
        `me/brokerages/${encodePathParam(params.brokerage_id)}/invite`,
        toJsonRequestOptions(options),
      ),
    postJson: <T>(
      params: { readonly brokerage_id: string },
      options?: ApiProxyJsonRequestOptions,
    ) =>
      api
        .post(
          `me/brokerages/${encodePathParam(params.brokerage_id)}/invite`,
          toJsonRequestOptions(options),
        )
        .json<T>(),
  },
  invitedBrokerage: {
    get: (params: { readonly code: string }, options?: ApiProxyRequestOptions) =>
      api.get(`me/brokerage-invites/${encodePathParam(params.code)}`, options),
    getJson: <T>(params: { readonly code: string }, options?: ApiProxyRequestOptions) =>
      api.get(`me/brokerage-invites/${encodePathParam(params.code)}`, options).json<T>(),
  },
  brokerageJoin: {
    post: (params: { readonly code: string }, options?: ApiProxyJsonRequestOptions) =>
      api.post(
        `me/brokerage-invites/${encodePathParam(params.code)}/join`,
        toJsonRequestOptions(options),
      ),
    postJson: <T>(params: { readonly code: string }, options?: ApiProxyJsonRequestOptions) =>
      api
        .post(
          `me/brokerage-invites/${encodePathParam(params.code)}/join`,
          toJsonRequestOptions(options),
        )
        .json<T>(),
  },
  officeMembers: {
    get: (params: { readonly brokerage_id: string }, options?: ApiProxyRequestOptions) =>
      api.get(`me/brokerages/${encodePathParam(params.brokerage_id)}/members`, options),
    getJson: <T>(params: { readonly brokerage_id: string }, options?: ApiProxyRequestOptions) =>
      api.get(`me/brokerages/${encodePathParam(params.brokerage_id)}/members`, options).json<T>(),
  },
  officeMemberRole: {
    post: (
      params: { readonly brokerage_id: string; readonly member_id: string },
      options?: ApiProxyJsonRequestOptions,
    ) =>
      api.post(
        `me/brokerages/${encodePathParam(params.brokerage_id)}/members/${encodePathParam(params.member_id)}`,
        toJsonRequestOptions(options),
      ),
    postJson: <T>(
      params: { readonly brokerage_id: string; readonly member_id: string },
      options?: ApiProxyJsonRequestOptions,
    ) =>
      api
        .post(
          `me/brokerages/${encodePathParam(params.brokerage_id)}/members/${encodePathParam(params.member_id)}`,
          toJsonRequestOptions(options),
        )
        .json<T>(),
  },
  officeMemberRemove: {
    post: (
      params: { readonly brokerage_id: string; readonly member_id: string },
      options?: ApiProxyJsonRequestOptions,
    ) =>
      api.post(
        `me/brokerages/${encodePathParam(params.brokerage_id)}/members/${encodePathParam(params.member_id)}/remove`,
        toJsonRequestOptions(options),
      ),
    postJson: <T>(
      params: { readonly brokerage_id: string; readonly member_id: string },
      options?: ApiProxyJsonRequestOptions,
    ) =>
      api
        .post(
          `me/brokerages/${encodePathParam(params.brokerage_id)}/members/${encodePathParam(params.member_id)}/remove`,
          toJsonRequestOptions(options),
        )
        .json<T>(),
  },
} as const;
