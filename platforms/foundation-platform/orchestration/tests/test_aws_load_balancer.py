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
        cls.idle = FRONTS["origin"]["keepalive_timeout_seconds"] + int(re.fullmatch(
            r"\$\{local\.fronts\.origin\.keepalive_timeout_seconds \+ (\d+)\}", cls.stack["resource"]["aws_lb"]["door"]["idle_timeout"])[1])

    def test_a_service_answers_before_the_front_stops_waiting(self):
        behind = [path.parent for path in aws_stack.PLATFORM.glob("services/*/service.json") if "door" in json.loads(path.read_text(encoding="utf-8"))]
        self.assertTrue(behind)
        for service in behind:
            self.assertLess(longest_answer(service), self.waits, service.name)

    def test_the_balancer_outwaits_the_fronts(self):
        self.assertGreater(self.idle, FRONTS["origin"]["keepalive_timeout_seconds"])
        self.assertGreater(self.idle, max(self.waits, *(door.get("read_timeout_seconds", 0) for door in FRONTS["doors"].values())))

    def test_a_leaving_server_finishes_what_the_front_still_waits_for(self):
        door = self.stack["locals"]["service_door"]
        self.assertEqual(door["drain_seconds"], "${{ for name, front in module.doors.fronts : name => front.waits }}")
        self.assertIn(f'"{door["health_check"]["path"]}"', SHELL.read_text(encoding="utf-8"))
        for name, group in self.stack["resource"]["aws_lb_target_group"].items():
            self.assertIn("drain_seconds", group["deregistration_delay"], name)

    def test_the_web_answers_the_balancer_and_keeps_its_connections_longer(self):
        web = json.loads((aws_stack.ROOT / "products" / "gongzzang" / "apps" / "web" / "service.json").read_text(encoding="utf-8"))
        self.assertEqual(FRONTS["fronts"][web["door"]]["application"], "gongzzang")
        module = (aws_stack.PLATFORM / "infra" / "service" / "main.tf").read_text(encoding="utf-8")
        self.assertIn('HOSTNAME = var.door == null ? "127.0.0.1" : "0.0.0.0"', module)
        self.assertIn("KEEP_ALIVE_TIMEOUT = tostring((var.platform.door.idle_seconds + 5) * 1000)", module)
        self.assertEqual(self.stack["locals"]["service_door"]["idle_seconds"], "${aws_lb.door.idle_timeout}")
        # What the balancer asks is what the container is asked: neither counts a visitor nor needs the database.
        self.assertIn('path                = var.next ? "/robots.txt" :', module)
        self.assertIn("GET /robots.txt ", aws_stack.contract()["ecs"]["health_checks"]["gongzzang-web"][-1])


if __name__ == "__main__":
    unittest.main()
