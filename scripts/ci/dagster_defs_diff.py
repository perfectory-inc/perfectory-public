"""What a change does to the AWS Dagster location's definitions: `dg list defs --json` of the change's base against
its head, as Markdown (scripts/verify/foundation-dagster-aws.sh prints it and adds it to the job summary).

    python3 dagster_defs_diff.py <base.json> <head.json>

A review aid, not a gate: a definition added, removed or changed is named, so a lane's new sensor (one with no stored
state starts RUNNING, paused-2026-12) or an asset's new deps or automation condition is seen before it deploys
(root ADR-0663, 2026-12-18 revision)."""

import json
import sys

# Of each kind, the field naming a definition and the fields whose change is shown.
KINDS = {
    "assets": ("asset_key", ("dependency_keys", "automation_condition", "kinds", "group_name", "is_executable")),
    "asset_checks": ("key", ("additional_deps",)),
    "jobs": ("name", ()),
    "schedules": ("name", ("cron_schedule",)),
    "sensors": ("name", ()),
}


def label(entry, field):
    value = entry.get(field)
    if field == "automation_condition" and isinstance(value, dict):
        return value.get("label")
    return sorted(value) if isinstance(value, list) else value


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
        lines += [f"- added `{key}`" for key in added]
        lines += [f"- removed `{key}`" for key in removed]
        for key in changed:
            moved = [f"{field}: {label(was[key], field)!r} -> {label(now[key], field)!r}" for field in fields
                     if label(now[key], field) != label(was[key], field)]
            lines.append(f"- changed `{key}`: " + "; ".join(moved))
    return lines


def main(argv):
    base, head = (json.loads(open(path, encoding="utf-8").read()) for path in argv[1:3])
    lines = diff(base, head)
    print("## AWS Dagster definitions against the base\n")
    print("\n".join(lines) if lines else "No definition added, removed or changed.")


if __name__ == "__main__":
    main(sys.argv)
