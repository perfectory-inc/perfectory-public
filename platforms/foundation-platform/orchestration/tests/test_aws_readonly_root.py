"""A service people reach from outside runs on a read-only root filesystem: what breaks into it can leave no file to run."""
import re
import unittest

import aws_stack

# Services whose containers keep a writable root, and why.
WRITABLE_SERVICES = {
    "identity": "Zitadel's console is reached through ECS Exec, whose agent does not start on a read-only root (AWS docs)",
    "staff": "ECS Exec, as identity",
    "dagster": "ECS Exec, as identity",
    "code_server": "Dagster writes its instance's files in its home",
}
WRITABLE_CONTAINERS = {("data_api", "meilisearch"): "the engine's work is writing its index and its scratch files"}


def containers(task: str) -> dict[str, str]:
    """Each container's source text by name."""
    text = str(aws_stack.body(f"aws_ecs_task_definition.{task}")["container_definitions"])
    return {re.search(r'name +=\s*"([^"]+)"', part).group(1): part for part in re.split(r"\n    \{\n", text)[1:]}


class ReadOnlyRoot(unittest.TestCase):
    def test_every_other_service_runs_on_a_read_only_root(self) -> None:
        services = aws_stack.stack()["resource"]["aws_ecs_service"]
        self.assertLessEqual(set(WRITABLE_SERVICES), set(services))
        checked = {(service, name): "readonlyRootFilesystem = true" in text
                   for service in set(services) - set(WRITABLE_SERVICES)
                   for name, text in containers(service).items() if re.search(r"essential +=\s*true", text)}
        self.assertEqual({key for key, readonly in checked.items() if not readonly}, set(WRITABLE_CONTAINERS))
        self.assertEqual(len(checked), 10, checked)

    def test_no_service_with_a_read_only_root_opens_ecs_exec(self) -> None:
        for name, service in aws_stack.stack()["resource"]["aws_ecs_service"].items():
            if name not in WRITABLE_SERVICES:
                self.assertFalse(service.get("enable_execute_command", False), name)


if __name__ == "__main__":
    unittest.main()
