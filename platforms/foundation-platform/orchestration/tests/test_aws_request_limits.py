"""Every wait of a request ends before the wait around it, from the database to ECS's kill.

An outer wait that ends first answers for work still going on inside: the person sees a failure and the write is kept,
or a request nobody waits for holds one of a service's few connections. LADDER is the one table of the values: each is
read where it is set, inner first.
"""

from __future__ import annotations

import re
import unittest

import aws_stack

REPO = aws_stack.STACK.parents[3]
STACK = "platforms/foundation-platform/infra/aws"
LIMITS = "platforms/foundation-platform/crates/foundation-shared-kernel/src/limits.rs"
CLIENT = "products/gongzzang/crates/foundation-platform-client/src/lib.rs"
WEB_API = "products/gongzzang/apps/web/lib/api.ts"
# (the wait, seconds, its file, how it is written there; the first group is the number)
LADDER = [
    ("a pool's connection", 3, LIMITS, r"DB_CONNECTION: Duration = Duration::from_secs\((\d+)\)"),
    ("a statement (the login's role)", 5, f"{STACK}/foundation-bootstrap.sql",
     r"foundation_listing SET statement_timeout = '(\d+)s'"),
    ("a platform request", 9, LIMITS, r" REQUEST: Duration = Duration::from_secs\((\d+)\)"),
    ("a platform request that asks somebody else", 20, LIMITS, r"LONG_REQUEST: Duration = Duration::from_secs\((\d+)\)"),
    ("gongzzang-api's call sent once", 21, CLIENT, r"SENT_ONCE: Duration = Duration::from_secs\((\d+)\)"),
    ("a gongzzang-api request", 22, "products/gongzzang/services/gongzzang-api/src/app.rs",
     r"REQUEST: Duration = Duration::from_secs\((\d+)\)"),
    ("the web server's call", 23, WEB_API, r"totalTimeout: (\d+)_000"),
    ("the browser's call", 24, WEB_API, r"  timeout: (\d+)_000,\n  hooks"),
    ("the tunnel's drain", 25, f"{STACK}/main.tf",
     r'TUNNEL_GRACE_PERIOD", value = "(\d+)s"'),
]
# The same waits in the services that cannot import LIMITS (another workspace, another language).
COPIES = [
    (3, "platforms/identity-platform/services/identity-api/src/state.rs", r"acquire_timeout\(.*from_secs\((\d+)\)"),
    (3, "products/gongzzang/services/gongzzang-api/src/startup.rs", r"acquire_timeout\(.*from_secs\((\d+)\)"),
    (3, "consoles/dawneer/server/src/main.rs", r"acquire_timeout\(.*from_secs\((\d+)\)"),
    (3, "products/gongzzang/apps/web/lib/session/db.ts", r"connectionTimeoutMillis: (\d+)_000"),
    (5, f"{STACK}/foundation-bootstrap.sql", r"foundation_member SET statement_timeout = '(\d+)s'"),
    (5, f"{STACK}/foundation-bootstrap.sql", r"dawneer_session SET statement_timeout = '(\d+)s'"),
    (5, f"{STACK}/gongzzang-bootstrap.sql", r"gongzzang_api SET statement_timeout = '(\d+)s'"),
    (5, f"{STACK}/gongzzang-bootstrap.sql", r"gongzzang_web SET statement_timeout = '(\d+)s'"),
    (5, f"{STACK}/identity-bootstrap.sql", r"identity_api SET statement_timeout = '(\d+)s'"),
    (9, "platforms/identity-platform/services/identity-api/src/routes/mod.rs",
     r"REQUEST: Duration = Duration::from_secs\((\d+)\)"),
]


def written(path: str, pattern: str) -> int:
    found = re.findall(pattern, (REPO / path).read_text(encoding="utf-8"))
    assert len(found) == 1, f"{path}: {pattern} is written {len(found)} times"
    return int(found[0])


class InnerWaitsEndFirst(unittest.TestCase):
    def test_each_wait_is_the_table_s(self) -> None:
        for name, seconds, path, pattern in LADDER:
            with self.subTest(wait=name):
                self.assertEqual(written(path, pattern), seconds)
        for seconds, path, pattern in COPIES:
            with self.subTest(copy=path, pattern=pattern):
                self.assertEqual(written(path, pattern), seconds)

    def test_each_wait_ends_before_the_one_around_it(self) -> None:
        waits = [seconds for _, seconds, _, _ in LADDER]
        self.assertEqual(waits, sorted(set(waits)))
        connection, statement, request = waits[:3]
        self.assertLess(connection + statement, request)
        self.assertLess(waits[-1], 30, "ECS kills a task 30 s after it asks it to stop (its default)")


if __name__ == "__main__":
    unittest.main()
