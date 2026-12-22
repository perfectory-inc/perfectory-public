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
DEPLOY = aws_stack.PLATFORM / "orchestration" / "deploy"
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
            address = body("local.database_address", stack)
            self.assertIn({"name": "PGSSLMODE", "value": "verify-full"}, address)
            self.assertIn("${local.database_roots}", address)
            self.assertEqual(body("local.database_roots", stack),
                             {"name": "PGSSLROOTCERT", "value": '${file("${path.module}/../../config/rds-ca.crt")}'})
        steps = [name for name, block in aws_stack.blocks() if name.startswith("aws_ecs_task_definition.")
                 and "local.database_address" in references(block)]
        self.assertEqual(len(steps), 6, steps)
        for step in steps:
            with self.subTest(step=step):
                self.assertIn("local.psql_trusts", references(body(step)))
                self.assertIsNone(re.search(r"sslmode=(?!verify-full)", str(body(step))))
        catalog = str(body("aws_ecs_task_definition.database_bootstrap", CATALOG))
        self.assertLess(catalog.index("PGSSLROOTCERT=/tmp/rds-ca.pem"), catalog.index("psql --no-psqlrc"))

    def test_every_connection_checks_the_server(self) -> None:
        # Whatever names a mode names this one: a connection that only encrypts would answer to anybody.
        places = [*aws_stack.STACK.glob("*.tf"), *CATALOG.glob("*.tf"), DEPLOY / "dagster.yaml",
                  *(DEPLOY.parent / "foundation_dagster").glob("*.py")]
        mode = re.compile(r"""(?:sslmode["']?\s*[=:]\s*["']?|SSL_?MODE"?\s*(?:=|, value =)\s*")([a-z-]+)""")
        found = {(place.name, each) for place in places for each in mode.findall(place.read_text(encoding="utf-8"))}
        self.assertEqual({each for _, each in found}, {"verify-full"}, found)
        self.assertGreaterEqual(len({name for name, _ in found}), 17, found)

    def test_every_task_that_connects_is_given_the_roots(self) -> None:
        # Its URLs, or the settings that hold one (Zitadel's, OpenFGA's: a file; Lakekeeper's carries them itself).
        for stack, expected in ((aws_stack.STACK, 17), (CATALOG, 5)):
            connecting = 0
            for name, block in aws_stack.blocks(stack):
                if not name.startswith("aws_ecs_task_definition."):
                    continue
                text = str(block)
                files = len(re.findall(r"local\.zitadel_environment|local\.authz_database_environment|sslrootcert=", text))
                inline = len(re.findall(r"sslmode=verify-full(?!&sslrootcert)", text))
                if not files + inline and "local.database_address" not in text and "local.catalog_environment" not in text:
                    continue
                connecting += 1
                with self.subTest(task=name):
                    self.assertEqual(text.count("local.trust.mount"), files)
                    self.assertEqual("local.trust.container" in text, files > 0)
                    self.assertEqual("'name': 'trust'" in text, files > 0)
                    if files:
                        self.assertIn("local.trust.after", text)
                    if "local.database_address" not in text:
                        self.assertEqual(text.count("local.database_roots"), inline)
            self.assertEqual(connecting, expected)
        self.assertIn("local.database_roots", references(body("local.catalog_environment", CATALOG)))

    def test_every_image_that_runs_our_python_or_the_publisher_names_the_file_it_holds(self) -> None:
        roots = "/opt/foundation-platform/current/config/rds-ca.crt"
        for image in ("aws", "aws-raon", "aws-tiles", "aws-dagster"):
            with self.subTest(image=image):
                lines = (DEPLOY / f"Dockerfile.{image}").read_text(encoding="utf-8").splitlines()
                self.assertIn(f"ENV PGSSLROOTCERT={roots}", lines)
                self.assertTrue({"COPY config /opt/foundation-platform/current/config", f"COPY config/rds-ca.crt {roots}"} & set(lines))


if __name__ == "__main__":
    unittest.main()
