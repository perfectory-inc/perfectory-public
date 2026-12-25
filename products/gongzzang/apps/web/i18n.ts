import { getRequestConfig } from "next-intl/server";

export default getRequestConfig(async () => {
  const locale = "ko";
  const [common, ...parts] = await Promise.all([
    import("./lib/i18n/ko.json"),
    import("./lib/i18n/messages/business.ko.json"),
    import("./lib/i18n/messages/deals.ko.json"),
    import("./lib/i18n/messages/find.ko.json"),
    import("./lib/i18n/messages/frame.ko.json"),
    import("./lib/i18n/messages/gate.ko.json"),
    import("./lib/i18n/messages/kept.ko.json"),
    import("./lib/i18n/messages/leads.ko.json"),
    import("./lib/i18n/messages/listings.ko.json"),
    import("./lib/i18n/messages/me.ko.json"),
    import("./lib/i18n/messages/notifications.ko.json"),
    import("./lib/i18n/messages/sell.ko.json"),
    import("./lib/i18n/messages/talks.ko.json"),
  ]);
  return {
    locale,
    messages: Object.assign({}, common.default, ...parts.map((part) => part.default)),
  };
});
