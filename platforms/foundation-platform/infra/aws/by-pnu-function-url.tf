# The address of the function that answers the by-PNU documents (by-pnu-function.tf). It takes signed calls alone, and the
# one permission to call it names this account's distributions: the front signs each question for it (infra/cdn main.tf,
# origin access control), and the front's visitor limits and cache are never gone round. The fixed layer refuses a CI role
# any other address or permission (infra/aws-ci-root).
resource "aws_lambda_function_url" "by_pnu_gateway" {
  function_name      = aws_lambda_function.by_pnu_gateway.function_name
  authorization_type = "AWS_IAM"
}

# A call through an address made since 2025-10 needs both permissions (Lambda developer guide, "Control access to Lambda
# function URLs"); the second holds for calls through the address alone.
resource "aws_lambda_permission" "by_pnu_front_url" {
  statement_id           = "front-asks-the-address"
  function_name          = aws_lambda_function.by_pnu_gateway.function_name
  action                 = "lambda:InvokeFunctionUrl"
  function_url_auth_type = "AWS_IAM"
  principal              = "cloudfront.amazonaws.com"
  source_arn             = "arn:aws:cloudfront::${local.contract.account.id}:distribution/*"
}

resource "aws_lambda_permission" "by_pnu_front" {
  statement_id             = "front-runs-the-function"
  function_name            = aws_lambda_function.by_pnu_gateway.function_name
  action                   = "lambda:InvokeFunction"
  invoked_via_function_url = true
  principal                = "cloudfront.amazonaws.com"
  source_arn               = "arn:aws:cloudfront::${local.contract.account.id}:distribution/*"
}
