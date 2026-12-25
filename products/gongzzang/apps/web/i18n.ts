import { getRequestConfig } from "next-intl/server";

export default getRequestConfig(async () => {
  const locale = "ko";
  const [common, ...parts] = await Promise.all([
    import("./lib/i18n/ko.json"),
    import("./lib/i18n/messages/business.ko.json"),
    import("./lib/i18n/messages/error.ko.json"),
    import("./lib/i18n/messages/find.ko.json"),
    import("./lib/i18n/messages/frame.ko.json"),
    import("./lib/i18n/messages/gate.ko.json"),
    import("./lib/i18n/messages/listings.ko.json"),
    import("./lib/i18n/messages/me.ko.json"),
  ]);
  return {
    locale,
    messages: Object.assign({}, common.default, ...parts.map((part) => part.default)),
  };
});
