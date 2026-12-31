"""Which checks a data contract's machine rules make: the one reading of the contract files.

The load lanes declare their checks from it (lanes.contract_definitions) and judge them by it after each
materialization of a table (contract_judge.py).

- `contract_columns_present`, when a contract names columns: every column it names is in the physical table;
- `contract_allowed_values_<column>`, one per `invalidValues` rule: every present value of the column is one of its
  `validValues`;
- `contract_region_codes_paired`, when it is a Silver table keyed by `pnu`: no row's PNU is under an abolished
  법정동 code the change table has no pair for;
- `contract_key_unique`, `contract_rows_by_sido` and `contract_resolution`, its table-level rules (health_rules): the
  checks every table carries after each load (table_health.py).
"""

import functools
import pathlib

import yaml

# Every contract check's name starts so, and no other check's does.
PREFIX = "contract_"
COLUMNS_PRESENT = PREFIX + "columns_present"
ALLOWED_VALUES = PREFIX + "allowed_values"
REGION_CODES_PAIRED = PREFIX + "region_codes_paired"
# The checks every table carries (table_health.py): its schema-level rules.
KEY_UNIQUE = PREFIX + "key_unique"
ROWS_BY_SIDO = PREFIX + "rows_by_sido"
RESOLUTION = PREFIX + "resolution"
PNU = "pnu"


def allowed_values_check(column):
    return f"{ALLOWED_VALUES}_{column}"


def is_allowed_values(rule):
    """An `invalidValues` rule with its validValues: the one column rule a lane judges."""
    return rule.get("metric") == "invalidValues" and "validValues" in (rule.get("arguments") or {})


def has_region_rule(table):
    """Whether the region rule holds for a contract's table: a Silver table keyed by `pnu`."""
    return table["physicalName"].startswith("silver.") and any(
        prop["name"] == PNU for prop in table.get("properties") or [])


def health_rules(table):
    """{check: what it reads} of a contract's table-level rules: `duplicateValues` (its key columns), and this
    platform's custom rules (engine `foundation`) by their `implementation.check`."""
    found = {}
    for rule in table.get("quality") or []:
        if rule.get("type") == "library" and rule.get("metric") == "duplicateValues":
            found[KEY_UNIQUE] = {"properties": list(rule["arguments"]["properties"])}
        elif rule.get("type") == "custom" and rule.get("engine") == "foundation":
            implementation = dict(rule["implementation"])
            check = PREFIX + implementation.pop("check")
            if check not in (ROWS_BY_SIDO, RESOLUTION):
                raise ValueError(f"{table['physicalName']}: no check reads the rule {check}")
            found[check] = implementation
    return found


def current_rows(contract):
    """The contract's rule of the table's current rows (render-data-contracts.py), over `{columns}`, `{source}` and
    `{filter}`; None for a table that keeps no versions per key."""
    return next((item["value"] for item in contract.get("customProperties") or [] if item["property"] == "currentRowsSql"), None)


def rules_of(contract):
    """(physical table, the checks its contract's machine rules make), in the file's column order; a
    column with two allowed-values rules is one check."""
    (table,) = contract["schema"]
    properties = table.get("properties") or []
    checks = [COLUMNS_PRESENT] if properties else []
    checks += [allowed_values_check(prop["name"]) for prop in properties
               for rule in prop.get("quality") or [] if is_allowed_values(rule)]
    checks += [REGION_CODES_PAIRED] if has_region_rule(table) else []
    checks += list(health_rules(table))
    return table["physicalName"], list(dict.fromkeys(checks))


def contract_rules(directory):
    """Physical table -> its contract's checks, of every contract file in `directory`. Read once per process: the
    files change only with a release, which reloads the code location."""
    return {table: rules_of(contract)[1] for table, contract in contracts(directory).items()}


def contracts(directory):
    """Physical table -> its contract (the parsed ODCS file), of every contract file in `directory`."""
    return dict(_contracts(str(directory)))


@functools.cache
def _contracts(directory):
    found = {}
    for path in sorted(pathlib.Path(directory).glob("*.odcs.yaml")):
        contract = yaml.safe_load(path.read_text(encoding="utf-8"))
        (table,) = contract["schema"]
        if table["physicalName"] in found:
            raise ValueError(f"two contracts describe {table['physicalName']}")
        found[table["physicalName"]] = contract
    return tuple(found.items())


def columns(contract):
    """The contract table's columns, in the file's order: (name, physical type, description, required, unique)."""
    (table,) = contract["schema"]
    return [(prop["name"], prop.get("physicalType") or prop.get("logicalType") or "", prop.get("description") or "",
             bool(prop.get("required")), bool(prop.get("unique") or prop.get("primaryKey")))
            for prop in table.get("properties") or []]


def team(contract):
    """The team the contract names as the table's owner (ODCS `team.name`), or None."""
    return (contract.get("team") or {}).get("name")
