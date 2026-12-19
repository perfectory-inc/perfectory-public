"""What a change does to the AWS Dagster location's definitions: `dg list defs --json` of the change's base against
its head, with each asset's code version and each sensor's and schedule's default status (`list`, which dg does not
print), as Markdown (scripts/verify/foundation-dagster-aws.sh prints it and adds it to the job summary).

    python3 dagster_defs_diff.py list <dagster dir>                      code versions and default statuses, as JSON
    python3 dagster_defs_diff.py [--same] <base.json> <head.json> [<base-list.json> <head-list.json>]

A review aid on main, not a gate: a definition added, removed or changed is named, so a lane's new sensor (one with no
stored state starts in its default status, paused-2026-12) or an asset's new deps, condition or code version is seen
before it deploys (root ADR-0663, 2026-12-18 revision). `--same` is the proof of a move (the repository layout
overhaul, coordinator 2026-12-18): any difference fails it, so a moved file that renames an asset, a check, a job, a
sensor or a schedule, or moves a lane's code version, is caught before it lands (`DEFS_SAME=1` in the verify script).
"""

import importlib
import json
import sys
import tomllib

# Of each kind, the field naming a definition and the fields whose change is shown.
KINDS = {
    "assets": ("asset_key", ("dependency_keys", "automation_condition", "kinds", "group_name", "is_executable")),
    "asset_checks": ("key", ("additional_deps",)),
    "jobs": ("name", ()),
    "schedules": ("name", ("cron_schedule",)),
    "sensors": ("name", ()),
    "code_versions": ("asset_key", ("code_version",)),
    "default_status": ("name", ("default_status",)),
}
# The entries of a kind shown by name; the rest are counted (a code version change moves every asset of its lane).
SHOWN = 30


def listing(dagster_dir):
    """{code_versions, default_status} of the location in `dagster_dir`: dg.toml's code location module."""
    with open(f"{dagster_dir}/dg.toml", "rb") as file:
        target = tomllib.load(file)["project"]["code_location_target_module"]
    sys.path.insert(0, dagster_dir)
    defs = importlib.import_module(target).defs

    repository = defs.get_repository_def()
    graph = repository.asset_graph
    return {
        "code_versions": [{"asset_key": key.to_user_string(), "code_version": graph.get(key).code_version}
                          for key in sorted(graph.get_all_asset_keys(), key=lambda key: key.to_user_string())],
        "default_status": sorted(({"name": each.name, "default_status": each.default_status.value}
                                  for each in [*repository.sensor_defs, *repository.schedule_defs]),
                                 key=lambda entry: entry["name"]),
    }


def label(entry, field):
    value = entry.get(field)
    if field == "automation_condition" and isinstance(value, dict):
        return value.get("label")
    return sorted(value) if isinstance(value, list) else value


def shown(lines):
    return lines[:SHOWN] + ([f"- ... and {len(lines) - SHOWN} more"] if len(lines) > SHOWN else [])


def diff(base, head):
    """Markdown lines of what `head` adds, removes and changes of `base`; none when they define the same."""
    lines = []
    for kind, (name, fields) in KINDS.items():
        was = {entry[name]: entry for entry in base.get(kind, [])}
        now = {entry[name]: entry for entry in head.get(kind, [])}
        added, removed = sorted(now.keys() - was.keys()), sorted(was.keys() - now.keys())
        changed = sorted(key for key in now.keys() & was.keys()
                         if any(label(now[key], field) != label(was[key], field) for field in fields))
        if not (added or removed or changed):
            continue
        lines.append(f"### {kind}: +{len(added)} -{len(removed)} ~{len(changed)}")
        lines += shown([f"- added `{key}`" for key in added])
        lines += shown([f"- removed `{key}`" for key in removed])
        lines += shown([f"- changed `{key}`: " + "; ".join(
            f"{field}: {label(was[key], field)!r} -> {label(now[key], field)!r}" for field in fields
            if label(now[key], field) != label(was[key], field)) for key in changed])
    return lines


def read(path):
    with open(path, encoding="utf-8") as handle:
        return json.load(handle)


def main(argv):
    if argv[1:2] == ["list"]:
        print(json.dumps(listing(argv[2])))
        return 0
    same = "--same" in argv
    paths = [each for each in argv[1:] if each != "--same"]
    base, head = read(paths[0]), read(paths[1])
    if len(paths) == 4:
        base.update(read(paths[2]))
        head.update(read(paths[3]))
    lines = diff(base, head)
    print("## AWS Dagster definitions against the base\n")
    print("\n".join(lines) if lines else "No definition added, removed or changed.")
    return 1 if same and lines else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
