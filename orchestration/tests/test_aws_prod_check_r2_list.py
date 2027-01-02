"""r2-list (aws/prod_check.py): counts the objects and bytes under a serving prefix with the vendor's read-only alias for
the checks, which only the check task's role invokes and which is minted on the serving area alone, and prints no
credential. Split from test_aws_prod_check.py, whose runner it uses."""

import io
import json
import unittest

import aws_stack
from aws_stack import statements
from test_aws_prod_check import CHECKS, CONTRACT, prod_check, run
from test_aws_prod_check_stack import STACK


class Lambda:
    """The vendor: the answer it gives, and what it was asked."""

    def __init__(self, answer):
        self.answer, self.asked = answer, []

    def invoke(self, **request):
        self.asked.append(request)
        return {"Payload": io.BytesIO(json.dumps(self.answer).encode())}


class R2:
    """R2's list of one bucket, in pages; the credentials and the account it was opened with."""

    def __init__(self, pages):
        self.pages, self.opened, self.listed = pages, None, None

    def __call__(self, account, reader):
        self.opened = (account, reader)
        return self

    def get_paginator(self, name):
        assert name == "list_objects_v2"
        return self

    def paginate(self, **request):
        self.listed = request
        return iter(self.pages)


READER = {"access_key_id": "AKIDEXAMPLE", "secret_access_key": "s3cr3t-value", "session_token": "t0ken-value"}
VENDED = {"account_id": "acct", "bucket": "lake", "expiration": "x", "writer": None, "reader": READER}


class R2ListCountsTheServingArea(unittest.TestCase):
    PAGES = [{"Contents": [{"Key": "serving/a/v1/p/1.json", "Size": 10}, {"Key": "serving/a/v1/p/2.json", "Size": 5},
                           {"Key": "serving/a/v2/x.json", "Size": 7}]},
             {"Contents": [{"Key": "serving/b/index.json", "Size": 1, "StorageClass": "STANDARD_IA"}]}, {}]

    def test_it_groups_the_objects_largest_first_then_the_total_and_prints_no_credential(self):
        vendor, r2 = Lambda(VENDED), R2(self.PAGES)
        code, lines = run(["r2-list", "{}"], clients={"lambda": vendor}, r2=r2)
        self.assertEqual(code, 0)
        self.assertEqual(lines[:-1], [{"prefix": "serving/a/v1/", "objects": 2, "bytes": 15},
                                      {"prefix": "serving/a/v2/", "objects": 1, "bytes": 7},
                                      {"prefix": "serving/b/index.json", "objects": 1, "bytes": 1},
                                      {"prefix": "serving/", "total": True, "groups": 3, "objects": 4, "bytes": 23,
                                       "classes": {"unsaid": 3, "STANDARD_IA": 1}}])
        self.assertEqual(lines[-1], {"check": "r2-list", "ok": True, "rows": 4})
        alias = CHECKS["r2_list"]["vend_alias"]
        (asked,) = vendor.asked
        self.assertEqual((asked["FunctionName"], asked["Qualifier"]), (f"{CONTRACT['tags']['project']}-r2-vend", alias))
        self.assertEqual(json.loads(asked["Payload"])["lane"], alias)
        self.assertEqual(r2.opened, ("acct", READER))
        self.assertEqual(r2.listed, {"Bucket": "lake", "Prefix": "serving/"})
        for secret in READER.values():
            self.assertNotIn(secret, json.dumps(lines))

    def test_depth_limit_and_a_narrower_prefix(self):
        r2 = R2(self.PAGES[:1])
        code, lines = run(["r2-list", json.dumps({"prefix": "serving/a/", "depth": 1, "limit": 1})],
                          clients={"lambda": Lambda(VENDED)}, r2=r2)
        self.assertEqual(code, 0)
        self.assertEqual(r2.listed["Prefix"], "serving/a/")
        self.assertEqual(lines[0], {"prefix": "serving/a/v1/", "objects": 2, "bytes": 15})
        self.assertEqual(lines[1]["groups"], 2)

    def test_a_prefix_outside_the_area_is_refused_and_a_vendor_without_a_reader_fails(self):
        for prefix in ("bronze/", "tables/"):
            r2 = R2([])
            code, _ = run(["r2-list", json.dumps({"prefix": prefix})], clients={"lambda": Lambda(VENDED)}, r2=r2)
            self.assertEqual((code, r2.listed["Prefix"]), (0, prefix))
        for prefix in ("control/", "serving/../control/", 'serving/"', "bronz"):
            code, lines = run(["r2-list", json.dumps({"prefix": prefix})], clients={"lambda": Lambda(VENDED)}, r2=R2([]))
            self.assertEqual(code, prod_check.REFUSED, prefix)
        code, lines = run(["r2-list", "{}"], clients={"lambda": Lambda({"inert": "r2-mint-token"})}, r2=R2([]))
        self.assertEqual(code, prod_check.FAILED)
        self.assertIn("r2-mint-token", lines[-1]["unfinished"])

    def test_the_alias_reads_its_areas_alone_and_only_the_check_role_invokes_it(self):
        lanes = " ".join(aws_stack.body("local.vendor_lanes").split())
        self.assertIn("(local.check_r2_list) = { write_prefixes = [] read_prefixes = local.check_r2_list_prefixes }", lanes)
        self.assertIn("local.contract.checks.r2_list.vend_alias", aws_stack.references(aws_stack.body("local.check_r2_list")))
        self.assertIn("local.contract.checks.r2_list.areas", aws_stack.references(aws_stack.body("local.check_r2_list_prefixes")))
        # Serving first (the default), then what a Deep Archive copy would hold; never control/ or work/.
        self.assertEqual(prod_check.R2_LIST_PREFIXES, ("serving/", "bronze/", "tables/"))
        self.assertIn("local.check_r2_list", aws_stack.references(aws_stack.body("aws_lambda_alias.check_r2_list")))
        role = statements("data.aws_iam_policy_document.check_r2_list", STACK)
        self.assertEqual(role["AskTheVendorForTheListedAreasReader"]["actions"], ["lambda:InvokeFunction"])
        self.assertEqual(role["AskTheVendorForTheListedAreasReader"]["resources"], ["${aws_lambda_alias.check_r2_list.arn}"])
        callers = [path.name for path in STACK.glob("*.tf") if "aws_lambda_alias.check_r2_list.arn" in path.read_text(encoding="utf-8")]
        self.assertEqual(callers, ["check.tf"])
