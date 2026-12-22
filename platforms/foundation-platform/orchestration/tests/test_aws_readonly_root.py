"""A service people reach from outside runs on a read-only root filesystem: what breaks into it can leave no file to run."""
import re
import unittest

import aws_stack

# Services whose containers keep a writable root, and why.
WRITABLE_SERVICES = {
    "identity": "Zitadel's console is reached through ECS Exec, opened when needed, whose agent does not start on a read-only root (AWS docs)",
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
        self.assertEqual(len(checked), 14, checked)

    def test_no_service_leaves_ecs_exec_open(self) -> None:
        for name, service in aws_stack.stack()["resource"]["aws_ecs_service"].items():
            self.assertFalse(service.get("enable_execute_command", False), name)

    def test_the_listing_api_writes_its_scratch_file_to_a_volume(self) -> None:
        """Its default, /tmp, is on the root: the places would silently be missing from the map."""
        api = containers("listing_api")["api"]
        self.assertIn('{ name = "FOUNDATION_PLATFORM_LISTING_API_COPY_DIR", value = local.data_api_serving }', api)
        self.assertIn("containerPath = local.data_api_serving", api)


if __name__ == "__main__":
    unittest.main()
