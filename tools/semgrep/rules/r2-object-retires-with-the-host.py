# Fixture for tools/semgrep/rules/r2-object-retires-with-the-host.yml (`opengrep scan --test`). Not run.
import importlib.util

# ruleid: r2-object-takes-no-new-caller
spec = importlib.util.spec_from_file_location("r2_object", "scripts/ops/r2_object.py")

# ruleid: r2-object-takes-no-new-caller
r2_object = importlib.util.module_from_spec(spec)

# ok: r2-object-takes-no-new-caller
key_check = "validate_relative_r2_object_key"
