"""The customers' listing photos' second copy (contract customer_photos) holds together: the lane reads the photo
form's sha256/ head and copies into the bucket the contract names. What the bucket keeps and what the lane's run role may
do there are infra/aws/tests'.
"""

import json
import pathlib
import unittest


PLATFORM = pathlib.Path(__file__).resolve().parents[2]
from foundation_dagster import collect_lane  # noqa: E402

CONTRACT = json.loads((PLATFORM / "config" / "aws-platform.contract.json").read_text(encoding="utf-8"))
PHOTOS = CONTRACT["customer_photos"]
LANE = CONTRACT["collect"]["lanes"][PHOTOS["lane"]]
FORM = json.loads((PLATFORM / "config" / "naming.contract.json").read_text(encoding="utf-8"))[
    "areas"]["media"]["forms"]["listing_photo"]


class TheCopyHoldsTogether(unittest.TestCase):
    def test_the_lane_reads_the_confirmed_photos_alone(self) -> None:
        head = FORM.split("{sha256}")[0]
        self.assertEqual(LANE["read_prefixes"], [head])
        self.assertEqual(LANE["environment"]["PREFIX"], head)
        self.assertEqual(LANE["write_prefixes"], [], "it writes nothing to R2")

    def test_its_environment_points_at_the_contract_s_bucket(self) -> None:
        env = collect_lane.environment(
            {**LANE, "env_prefix": "P", "command": LANE["command"]},
            {"writer": {"access_key_id": "", "secret_access_key": "", "session_token": ""}, "bucket": "b",
             "account_id": "a"}, "url", {}, pathlib.Path("w"), "refresh")
        self.assertEqual((env["P_BUCKET"], env["P_REGION"]), (PHOTOS["copy_bucket"], CONTRACT["region"]))


if __name__ == "__main__":
    unittest.main()
