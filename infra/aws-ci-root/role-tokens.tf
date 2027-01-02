# The account issues a role a token of its own (IAM outbound identity federation): a role allowed
# sts:GetWebIdentityToken proves who it is to a service outside AWS without a secret. On alone it lets no role ask. It
# is the account's one switch, which the ceiling keeps from every CI role (boundaries.tf identity_writes), so it is
# here. Turned off and on again, the issuer signs with new keys, and who checks the tokens may refuse them for hours.
resource "aws_iam_outbound_web_identity_federation" "account" {
  lifecycle {
    prevent_destroy = true
  }
}
