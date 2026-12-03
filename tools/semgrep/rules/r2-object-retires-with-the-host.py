# Fixture for tools/semgrep/rules/r2-object-retires-with-the-host.yml (`opengrep scan --test`). Not run.
import importlib.util

# ruleid: r2-object-takes-no-new-caller
spec = importlib.util.spec_from_file_location("r2_object", "scripts/ops/r2_object.py")

# ruleid: r2-object-takes-no-new-caller
import r2_object  # noqa: E402

# ok: r2-object-takes-no-new-caller
key = validate_relative_r2_object_key("bronze/x.zip", "key")
