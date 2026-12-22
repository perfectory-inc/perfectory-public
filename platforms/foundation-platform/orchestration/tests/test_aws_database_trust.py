"""The database proves it is ours before a step sends it a password: verify-full against RDS's own roots (config/rds-ca.crt)."""
import os
import pathlib
import re
import shutil
import ssl
import subprocess
import tempfile
import time
import unittest

import aws_stack
from aws_stack import body, references

CERTIFICATES = aws_stack.PLATFORM / "config" / "rds-ca.crt"
CATALOG = aws_stack.STACK.parent / "aws-lakekeeper"


class TheDatabaseProvesItself(unittest.TestCase):
    def test_the_certificates_are_the_regions_rds_roots_and_long_lived(self) -> None:
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
        context.load_verify_locations(cafile=str(CERTIFICATES))
        roots = context.get_ca_certs()
        names = {value for root in roots for ((key, value),) in root["subject"] if key == "commonName"}
        region = aws_stack.contract()["region"]
        self.assertEqual(names, {f"Amazon RDS {region} Root CA {key} G1" for key in ("RSA2048", "RSA4096", "ECC384")})
        for root in roots:
            self.assertEqual(root["subject"], root["issuer"])
            self.assertGreater(ssl.cert_time_to_seconds(root["notAfter"]) - time.time(), 5 * 365 * 86400)

    @unittest.skipUnless(shutil.which("sh"), "sh is not installed")
    def test_psql_is_given_them_as_a_file(self) -> None:
        with tempfile.TemporaryDirectory() as scratch:
            trusts = body("local.psql_trusts").replace("/tmp/", pathlib.Path(scratch).as_posix() + "/")
            run = subprocess.run(["sh", "-c", trusts + ' && cat "$PGSSLROOTCERT"'], capture_output=True, check=True,
                                 env={**os.environ, "PGSSLROOTCERT": CERTIFICATES.read_text(encoding="ascii")})
        # A shell variable set from a file keeps its last line's end; Terraform's file() does too.
        self.assertEqual(run.stdout.replace(b"\r\n", b"\n").decode(), CERTIFICATES.read_text(encoding="ascii"))

    def test_every_step_before_a_service_moves_checks_the_server(self) -> None:
        for stack in (aws_stack.STACK, CATALOG):
            address = {each["name"]: each["value"] for each in body("local.database_address", stack)}
            self.assertEqual(address["PGSSLMODE"], "verify-full")
            self.assertEqual(address["PGSSLROOTCERT"], '${file("${path.module}/../../config/rds-ca.crt")}')
        steps = [name for name, block in aws_stack.blocks() if name.startswith("aws_ecs_task_definition.")
                 and "local.database_address" in references(block)]
        self.assertEqual(len(steps), 6, steps)
        for step in steps:
            with self.subTest(step=step):
                self.assertIn("local.psql_trusts", references(body(step)))
                self.assertIsNone(re.search(r"sslmode=(?!verify-full)", str(body(step))))
        catalog = str(body("aws_ecs_task_definition.database_bootstrap", CATALOG))
        self.assertLess(catalog.index("PGSSLROOTCERT=/tmp/rds-ca.pem"), catalog.index("psql --no-psqlrc"))


if __name__ == "__main__":
    unittest.main()
