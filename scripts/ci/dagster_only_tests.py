"""The orchestration tests that skip where Dagster is not installed, as pytest node ids, one a line.

The default CI runner has no Dagster and skips them; scripts/verify/foundation-dagster-aws.sh runs what this lists,
whatever its file is called, and leaves the rest of the file to the default runner.
"""

import ast
import pathlib
import re
import sys

SKIPS_FOR_DAGSTER = re.compile(r"skip\w*\(.*dagster", re.IGNORECASE)


def node_ids(name, text):
    """Of the test file `name` holding `text`: the classes, and the tests of the other classes, that so skip."""
    for node in ast.parse(text).body:
        if not isinstance(node, ast.ClassDef):
            continue
        if any(SKIPS_FOR_DAGSTER.search(ast.unparse(decorator)) for decorator in node.decorator_list):
            yield f"{name}::{node.name}"
            continue
        for test in node.body:
            if (isinstance(test, ast.FunctionDef) and test.name.startswith("test")
                    and SKIPS_FOR_DAGSTER.search(ast.unparse(test))):
                yield f"{name}::{node.name}::{test.name}"


if __name__ == "__main__":
    for file in sorted(pathlib.Path(sys.argv[1]).glob("test_*.py")):
        whole = file.name.startswith("test_dagster_")
        for node_id in [file.as_posix()] if whole else node_ids(file.as_posix(), file.read_text(encoding="utf-8")):
            print(node_id)
