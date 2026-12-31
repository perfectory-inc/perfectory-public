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
DEPLOY = aws_stack.PLATFORM / "orchestration" / "deploy"
TRUST = "module.database_trust."
# Settings that hold an address of a database and are written once for more than one task.
SHARED = r"local\.(?:zitadel|authz_database|catalog)_environment"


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
        for directory, count in ((None, 3), (INFRA / "aws-lakekeeper", 1)):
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

    def test_every_connection_checks_the_server(self) -> None:
        # Whatever names a mode names this one: a connection that only encrypts would answer to anybody.
        places = [*(place for stack in ("aws-base", "aws", "aws-lakekeeper", "database-trust") for place in (INFRA / stack).glob("*.*")),
                  DEPLOY / "dagster.yaml", *(DEPLOY.parent / "foundation_dagster").glob("*.py")]
        mode = re.compile(r"""(?:sslmode["']?\s*[=:]\s*["']?|SSL_?MODE"?\s*(?:=|, value =)\s*")([a-z-]+)""")
        found = {(place.name, each) for place in places if place.suffix in (".tf", ".py", ".yaml")
                 for each in mode.findall(place.read_text(encoding="utf-8"))}
        self.assertEqual({each for _, each in found}, {"verify-full"}, found)
        self.assertGreaterEqual(len({name for name, _ in found}), 15, found)

    def test_every_task_that_connects_is_given_the_roots(self) -> None:
        # A container of our own Dagster image has the file in it; every other mounts what the first one wrote.
        # A service our module makes is one program: what its call passes stands in the text once for each use.
        services = {f"aws_ecs_task_definition.{name}" for name, call in aws_stack.stack()["module"].items() if call["source"] == "../service"}
        for directory, count in ((None, 13), (INFRA / "aws-lakekeeper", 5)):
            connecting = 0
            for name, block in aws_stack.blocks(directory):
                text = str(block)
                if not name.startswith("aws_ecs_task_definition.") or "local.database_address" in text:
                    connecting += name.startswith("aws_ecs_task_definition.")
                    continue
                readers = len(re.findall(SHARED + "|sslrootcert=", text))
                held = len(re.findall("sslmode=verify-full(?!&sslrootcert)", text))
                if not readers + held:
                    continue
                connecting += 1
                with self.subTest(task=name):
                    mounts = text.count(TRUST + "mount")
                    if name in services:
                        mounts, readers, held = min(mounts, 1), min(readers, 1), min(held, 1)
                    self.assertEqual(mounts, readers)
                    for part in ("volume", "container", "after"):
                        self.assertEqual(TRUST + part in text, readers > 0, part)
                    self.assertGreaterEqual(text.count("var.dagster_image"), held)
            self.assertEqual(connecting, count)

    def test_every_image_that_asks_a_database_names_the_file_it_holds(self) -> None:
        roots = "/opt/foundation-platform/current/config/rds-ca.crt"
        asking = [image for image in DEPLOY.glob("Dockerfile.*")
                  if re.search(r"^COPY .*(?:foundation-outbox-publisher |dagster\.yaml )", image.read_text(encoding="utf-8"), re.M)]
        self.assertGreaterEqual(len(asking), 5, asking)
        for image in asking:
            with self.subTest(image=image.name):
                lines = image.read_text(encoding="utf-8").splitlines()
                self.assertIn(f"ENV PGSSLROOTCERT={roots}", lines)
                self.assertTrue({"COPY config /opt/foundation-platform/current/config", f"COPY config/rds-ca.crt {roots}"} & set(lines))


if __name__ == "__main__":
    unittest.main()
