"""The times of the way in (infra/aws load-balancer.tf) work together: whoever is asked outwaits whoever asks, so a
deployment and an idle connection lose no request."""

import json
import pathlib
import re
import unittest

import aws_stack

FRONTS = json.loads((aws_stack.PLATFORM / "config" / "cdn-front-door.contract.json").read_text(encoding="utf-8"))
SHELL = aws_stack.PLATFORM / "crates" / "technical" / "service-shell" / "src" / "run.rs"
SECONDS = re.compile(r"Duration::from_(secs|mins)\((\d+)\)")


def longest_answer(service: pathlib.Path) -> int:
    """The longest a route of `service` may take: the shell's usual limit, or one its routes name."""
    limits = SECONDS.findall((service / "src" / "routes.rs").read_text(encoding="utf-8"))
    usual = SECONDS.search(SHELL.read_text(encoding="utf-8"), SHELL.read_text(encoding="utf-8").index("answer_within: Duration::"))
    return max(int(number) * (60 if unit == "mins" else 1) for unit, number in [*limits, usual.groups()])


class LoadBalancerTimesTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.stack = aws_stack.stack()
        cls.waits = FRONTS["load_balancer"]["read_timeout_seconds"]
        cls.behind = [path.parent for path in aws_stack.PLATFORM.glob("services/*/service.json") if "door" in json.loads(path.read_text(encoding="utf-8"))]
        assert cls.behind

    def test_a_service_with_a_door_is_the_shells(self):
        """The shell's Api alone counts visitors, checks a partner's key, says whose browsers may read and answers the
        balancer's look; a service that builds its own router would stand at the door without them."""
        for service in self.behind:
            self.assertTrue(any("Api::new()" in source.read_text(encoding="utf-8") for source in service.glob("src/**/*.rs")), service.name)

    def test_a_service_answers_before_the_front_stops_waiting(self):
        for service in self.behind:
            self.assertLess(longest_answer(service), self.waits, service.name)

    def test_the_balancer_outwaits_the_fronts(self):
        [longer] = re.fullmatch(r"\$\{local\.fronts\.origin\.keepalive_timeout_seconds \+ (\d+)\}", self.stack["resource"]["aws_lb"]["door"]["idle_timeout"]).groups()
        idle = FRONTS["origin"]["keepalive_timeout_seconds"] + int(longer)
        self.assertGreater(idle, FRONTS["origin"]["keepalive_timeout_seconds"])
        self.assertGreater(idle, max(self.waits, *(door.get("read_timeout_seconds", 0) for door in FRONTS["doors"].values())))

    def test_a_leaving_server_finishes_what_the_front_still_waits_for(self):
        door = self.stack["locals"]["service_door"]
        self.assertEqual(door["drain_seconds"], "${local.fronts.load_balancer.read_timeout_seconds}")
        self.assertIn(f'"{door["health_check"]["path"]}"', SHELL.read_text(encoding="utf-8"))
        for name, group in self.stack["resource"]["aws_lb_target_group"].items():
            self.assertIn("drain_seconds", group["deregistration_delay"], name)


if __name__ == "__main__":
    unittest.main()
