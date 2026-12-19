# Naver's user endpoint, flat (contract identity.member_login.naver_userinfo): the members' Naver sign-in's user endpoint
# at the Zitadel (infra/identity-zitadel zitadel_org_idp_oauth). The code is naver-userinfo.mjs (its test
# naver-userinfo.test.mjs, run by orchestration/tests/test_naver_userinfo_worker.py). No binding: it holds no secret
# and calls Naver alone.

locals {
  naver_userinfo = local.platform.identity.member_login.naver_userinfo
}

resource "cloudflare_workers_script" "naver_userinfo" {
  account_id         = var.account_id
  script_name        = local.naver_userinfo.worker
  content            = file("${path.module}/naver-userinfo.mjs")
  main_module        = "naver-userinfo.mjs"
  compatibility_date = local.naver_userinfo.compatibility_date
  observability      = { enabled = true }
}

resource "cloudflare_workers_custom_domain" "naver_userinfo" {
  account_id = var.account_id
  zone_id    = data.cloudflare_zone.issuer.zone_id
  hostname   = local.naver_userinfo.hostname
  service    = cloudflare_workers_script.naver_userinfo.script_name
}
