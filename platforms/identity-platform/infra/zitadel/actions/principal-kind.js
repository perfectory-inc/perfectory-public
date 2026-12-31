function principalKind(ctx, api) {
  var user = ctx.v1.getUser();
  var kind = (user !== undefined && user.machine !== undefined) ? "service" : "staff";
  api.v1.claims.setClaim("principal_kind", kind);
  if (user === undefined || user.human === undefined) { return; }
  // The name an administrator gave (foundation-api staff_accounts): the profile's own is the person's to change.
  var given = ctx.v1.user.getMetadata().metadata.filter(function (entry) { return entry.key === "staff_name"; });
  // Zitadel reads a value that happens to be JSON: a name of digits alone would be a number.
  if (given.length === 1) { api.v1.claims.setClaim("staff_name", String(given[0].value)); }
}
