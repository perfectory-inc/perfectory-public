"""The data contracts' machine rules as Dagster asset checks (root ADR-0609 §2, ADR-0432 §5).

Every contract file (contracts/data/*.odcs.yaml, generated from the lakehouse contracts and the pipeline
graph, root ADR-0123) declares, on the graph node whose `table_name` is its `physicalName`:

- `contract_columns_present`, when it names columns: every column it names is in the physical table;
- `contract_allowed_values_<column>`, one per `invalidValues` rule: every present value of the column
  is one of its `validValues`;
- `contract_region_codes_paired`, when it is a Silver table keyed by `pnu`: no row's PNU is under an
  abolished 법정동 code the change table has no pair for (a Gold reader translates a code only through
  a pair, so such a row reaches no served parcel).

No asset key, table or column is written here: a rule is added, changed or removed by its contract.
The quality job's unit (scripts/ops/data-quality-check.py) runs the rules with the publisher's DuckDB
and reports each result through its journal as a Pipes `report_asset_check` line; the op that ran the
unit logs it as the check's evaluation (run_jobs.py, systemd_pipes.SystemdRun.check_evaluations). That
job, REPORTER, is the one run that judges tables it does not write: judging what others write is its
work. The unit gives the severity (WARN while a contract is report-only, ERROR once enforced); a check
never blocks, since no run that materializes the table runs it. Run on its own, a check re-states the
newest evaluation the quality job reported.
"""

from dagster import AssetCheckKey, AssetCheckResult

import contract_rules as rules_module
import observe_assets
from asset_checks import Declared, Kind
from contract_rules import (ALLOWED_VALUES, COLUMNS_PRESENT, KEY_UNIQUE, PREFIX, REGION_CODES_PAIRED,  # noqa: F401
                            RESOLUTION, ROWS_BY_SIDO, allowed_values_check)
from takeover_checks import RESTATED_FROM, reported_evaluation

# The definition group the checks are declared under, and the one job whose unit reports them.
GROUP = "data-quality"
REPORTER = "data_quality"


def contract_rules(directory=None):
    """Physical table -> its contract's checks, of every contract file (contract_rules.py, the one reading of the
    rules). Read once per process: every run of every job asks for the checks it reports (run_jobs.reported_checks),
    and the files change only with a release, which reloads the code location."""
    try:
        return rules_module.contract_rules(observe_assets.job_specs.CONTRACTS if directory is None else directory)
    except ValueError as error:
        raise observe_assets.job_specs.JobListError(str(error)) from None


def kind_of(check):
    """The kind a contract check is of, or None for any other check. Every check named `contract_*` is
    one: no definition may declare such a name (asset_checks.declared), so the prefix is the rule
    foundation-api reads them by too (facts/dagster.rs)."""
    if check in (COLUMNS_PRESENT, REGION_CODES_PAIRED, KEY_UNIQUE, ROWS_BY_SIDO, RESOLUTION):
        return check
    if check.startswith(ALLOWED_VALUES + "_"):
        return ALLOWED_VALUES
    return None


def declared(graph, keys, rules=None):
    """The contract checks, each on the graph node its contract's table is; a contract whose table no
    node names is refused (the contracts are generated from the graph, so it is drift)."""
    rules = contract_rules() if rules is None else rules
    nodes = {node["table_name"]: node for node in graph["nodes"] if node.get("table_name")}
    missing = sorted(set(rules) - set(nodes))
    if missing:
        raise observe_assets.job_specs.JobListError(f"contracts describe tables no pipeline-graph node names: {missing}")
    return [Declared(GROUP, check, nodes[table], (), False, keys, kind=kind_of(check))
            for table, checks in sorted(rules.items()) for check in checks]


def restate(context, check):
    """The newest evaluation the quality job reported, re-stated; a failure when there is none yet."""
    found = reported_evaluation(context.instance, AssetCheckKey(check.key(), check.check), context.run_id)
    if found is None:
        return AssetCheckResult(passed=False, severity=check.severity,
                                metadata={"reason": "the quality job has not reported this check yet; its next run does",
                                          RESTATED_FROM: ""})
    run_id, evaluation = found
    metadata = {name: value.value for name, value in (evaluation.metadata or {}).items()}
    return AssetCheckResult(passed=evaluation.passed, severity=evaluation.severity,
                            metadata={**metadata, RESTATED_FROM: run_id})


KINDS = {
    COLUMNS_PRESENT: Kind(
        description=("Does the physical table hold every column its data contract names? Reported by the "
                     "quality job (data-quality-check.py); run alone, it re-states the newest report."),
        evaluate=restate,
    ),
    ALLOWED_VALUES: Kind(
        description=("Is every present value of the column one of the values its data contract allows? "
                     "Reported by the quality job (data-quality-check.py); run alone, it re-states the newest report."),
        evaluate=restate,
    ),
    REGION_CODES_PAIRED: Kind(
        description=("Is every row's PNU under a 법정동 code that is current, or abolished with a pair in the "
                     "change table? A row under an abolished code with no pair is the bridge's to place "
                     "(registry_pending, root ADR-0646 §1-6): reported at WARN, never stopping a load. Reported by "
                     "the quality job (data-quality-check.py); run alone, it re-states the newest report."),
        evaluate=restate,
    ),
    KEY_UNIQUE: Kind(
        description=("Does each current row have its own key (in a table that keeps tied rows, is each current row its "
                     "own row)? The gate table_key_unique (root ADR-0609 addendum 2026-12-15). Reported by the quality "
                     "job; run alone, it re-states the newest report."),
        evaluate=restate,
    ),
    ROWS_BY_SIDO: Kind(
        description=("Did no 시도 lose its current rows to the load, against the previous evaluation? The gate "
                     "table_rows_by_sido (root ADR-0609 addendum 2026-12-15). Reported by the quality job; run alone, it "
                     "re-states the newest report."),
        evaluate=restate,
    ),
    RESOLUTION: Kind(
        description=("Did the rows the resolver placed, and those it placed by an inferred method, not worsen against "
                     "the previous evaluation? The gate parcel_source_resolution's numbers (root ADR-0646, ADR-0609 "
                     "addendum 2026-12-15). Reported by the quality job; run alone, it re-states the newest report."),
        evaluate=restate,
    ),
}
