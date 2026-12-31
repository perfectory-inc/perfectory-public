"""The function that answers the by-PNU documents (infra/aws/by-pnu-function.tf): it may read every file its source reads,
and nothing else of the work store, and it writes none."""

from __future__ import annotations

import json
import unittest

import aws_stack

CONNECTIONS = json.loads((aws_stack.PLATFORM / "config" / "r2-connections.contract.json").read_text(encoding="utf-8"))
SERVED = [prefix for prefix in json.loads(aws_stack.CONTRACT.read_text(encoding="utf-8"))["collect"]["work_store"]["prefixes"]
          if prefix.startswith("serving/")]


class TheFunctionReadsWhatIsServed(unittest.TestCase):
    def test_its_role_reads_the_served_places_and_writes_only_its_log(self):
        policy = aws_stack.statements("data.aws_iam_policy_document.by_pnu_function")
        self.assertEqual({sid: each["actions"] for sid, each in policy.items()}, {
            "ReadTheServedFiles": ["s3:GetObject"], "KnowAFileIsMissing": ["s3:ListBucket"],
            "WriteItsLog": ["logs:CreateLogStream", "logs:PutLogEvents"]})
        self.assertEqual(policy["ReadTheServedFiles"]["resources"], "${[for prefix in local.by_pnu_served : \"${local.work_bucket}/${prefix}*\"]}")
        [only] = policy["KnowAFileIsMissing"]["condition"]
        self.assertEqual((only["variable"], only["values"]), ("s3:prefix", "${[for prefix in local.by_pnu_served : \"${prefix}*\"]}"))

    def test_every_file_its_source_reads_is_in_one_of_them(self):
        blocks = [CONNECTIONS["parcel_by_pnu_gateway"], CONNECTIONS["building_by_pnu_gateway"], *CONNECTIONS["by_pnu_lanes"].values()]
        # A lane of a kind has its folder under its host block's (by_pnu_lane_rule), so the hosts say them all.
        read = [value for block in blocks if "object_key" in block
                for value in (*block["object_key"].values(), block["section_packs"]["root"])
                if isinstance(value, str) and value.startswith("serving/")]
        read += [CONNECTIONS["serving_edition"]["object_key"], CONNECTIONS["public_closing"]["object_key"]]
        self.assertGreater(len(read), 8)
        self.assertEqual([path for path in read if not any(path.startswith(prefix) for prefix in SERVED)], [])


if __name__ == "__main__":
    unittest.main()
