"""A lease's RDS requests as the AWS code location's botocore checks them (restored_database.py).

What failing this prevents: a request parameter the image's botocore lacks, refused before RDS is asked;
the first member run failed so on 2026-12-18 (KmsKeyId, botocore 1.44.10). The lock's botocore is in the image this
suite runs in (scripts/verify/foundation-dagster-aws.sh), not on the default runner, so it skips there with Dagster's.
"""

import unittest

from test_aws_restored_database import FakeRds, lease

try:
    import dagster
except ImportError:  # pragma: no cover - the image installs it
    dagster = None


@unittest.skipIf(dagster is None, "requires dagster (the AWS code location's lock)")
class BotoTakesTheRequestsTest(unittest.TestCase):
    def test_every_request_a_lease_sends_is_one_the_image_botocore_takes(self):
        import botocore.session
        import botocore.validate

        model = botocore.session.get_session().get_service_model("rds")

        def check(operation, request):
            report = botocore.validate.ParamValidator().validate(request, model.operation_model(operation).input_shape)
            self.assertFalse(report.has_errors(), report.generate_report())

        rds = FakeRds()
        rds.check = check
        with lease(rds, []):
            pass
        self.assertEqual([call for call, _ in rds.calls], ["restore", "restore", "modify", "modify", "delete", "delete"])


if __name__ == "__main__":
    unittest.main()
