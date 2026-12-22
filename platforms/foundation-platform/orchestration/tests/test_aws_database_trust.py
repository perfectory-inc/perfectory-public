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
from aws_stack import references

CERTIFICATES = aws_stack.PLATFORM / "config" / "rds-ca.crt"
INFRA = aws_stack.STACK.parent
TRUST = "module.database_trust."


def trust(output: str):
    return aws_stack.stack(INFRA / "database-trust")["output"][output]["value"]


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
    def test_the_first_container_writes_the_file_the_others_read(self) -> None:
        container, environment = trust("container"), {each["name"]: each["value"] for each in trust("environment")}
        self.assertEqual(environment, {"PGSSLMODE": "verify-full", "PGSSLROOTCERT": "${local.file}"})
        [variable] = container["environment"]
        self.assertEqual(variable["value"], '${file("${path.module}/../../config/rds-ca.crt")}')
        with tempfile.TemporaryDirectory() as scratch:
            written = pathlib.Path(scratch) / "roots.pem"
            [command] = container["command"]
            subprocess.run(["sh", "-c", command.replace("${local.file}", f"'{written.as_posix()}'")], check=True,
                           env={**os.environ, variable["name"]: CERTIFICATES.read_text(encoding="ascii")})
            self.assertEqual(written.read_text(encoding="ascii"), CERTIFICATES.read_text(encoding="ascii"))

    def test_every_step_before_a_service_moves_checks_the_server(self) -> None:
        for directory, count in ((None, 4), (INFRA / "aws-lakekeeper", 1)):
            address = aws_stack.body("local.database_address", directory)
            self.assertIn(TRUST + "environment", references(address))
            steps = [(name, block) for name, block in aws_stack.blocks(directory)
                     if name.startswith("aws_ecs_task_definition.") and "local.database_address" in references(block)]
            self.assertEqual(len(steps), count, [name for name, _ in steps])
            for name, step in steps:
                with self.subTest(step=name):
                    for part in ("volume", "container", "after", "mount"):
                        self.assertIn(TRUST + part, references(step))
                    self.assertIsNone(re.search(r"sslmode=(?!verify-full)", str(step)))


if __name__ == "__main__":
    unittest.main()
