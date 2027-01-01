"""What starts a run without a person, said once: the conditions, each on the job it starts, and the two sensors that ask them.

One sensor evaluates every job it holds in one tick (contract dagster.automation.reason), so a lane is no sensor of its own:
`data_automation` holds what collects or builds data, `platform_automation` what keeps the platform itself. A job's run takes
the job's own tags (run_coordinator.py), since a sensor's would be the same for every job.

What one tick over every lane asks of a condition, which a sensor a lane met by chance:
- a lane that reads a table and what is built from that table waits until what is built comes to rest (`at_rest`), or it runs
  twice for one change;
- an input that changed while the lane ran is asked for after the run (`load`): the run's end would count as its answer.

Dagster writes a job's whole tree of answers each time one of them moves and keeps it thirty days, so what is the same for
every table of a lane (its inputs, its runs) is asked of one of them, and only what each has of its own of every one.

Conditions on jobs and the sensor's `asset_job_keys` are previews in Dagster 1.13.27: both are used here alone."""

import functools
import operator
import warnings

from dagster import (AssetCheckKey, AssetKey, AssetSelection, AutomationCondition, AutomationConditionSensorDefinition,
                     define_asset_job)

from foundation_dagster import collect_lane
from foundation_dagster.dagster_internals import AssetJobKey

# A condition of any of the assets a job builds.
JOB = AutomationCondition.any_job_root_assets_match
# The assets of the Bronze sources the files' lanes land (lanes.bronze_key).
BRONZE = "bronze"
# The checks a condition reads; lanes.py says what each run records of them.
READY = "ready"
# Failed when a rule ended the run, or when its failures spent the lanes' one retry budget with its code and its inputs
# unchanged: what comes back with nothing changed is not asked for again.
NOT_STOPPED = "not_stopped"
# Failed beside NOT_STOPPED when the budget, not a rule, stopped the table: a new release asks for it once more. A fix of
# the publisher's Rust moves no code version of a lane that has none of its own.
WITHIN_BUDGET = "within_retry_budget"
# Failed when a run stopped at its time limit before the last of its tables: the lane is asked for again at once.
WITHIN_TIME_LIMIT = "within_time_limit"
# The release as an asset nothing runs: its code version is the image the code server runs (DAGSTER_CURRENT_IMAGE,
# infra/aws/code-servers.tf), so a new release is a code version change that any condition can read.
RELEASE = AssetKey(["release"])
CURRENT_IMAGE_ENV = "DAGSTER_CURRENT_IMAGE"

# An input whose data version changed, not any materialization of it: every lane's run materializes, changed or not.
INPUTS_CHANGED = AutomationCondition.any_deps_match(AutomationCondition.data_version_changed()).with_label("inputs_changed")
# A run is landing files of a source the load reads. No run makes the source's own asset (lanes.bronze_key), so the files'
# asset above it is asked.
RECEIVING = (AutomationCondition.any_deps_match(AutomationCondition.any_deps_in_progress())
             .allow(AssetSelection.key_prefixes(BRONZE, include_sources=True))).with_label("receiving")


def itself(condition):
    """A condition of the asset it is on, where JOB is of a job's."""
    return condition


def idle(of):
    """No run of it, or of what it reads, is in progress."""
    return ~of(AutomationCondition.in_progress() | AutomationCondition.any_deps_in_progress())


def tick(declared):
    """The tick of a declared schedule (collect_lane.cron_of)."""
    return AutomationCondition.cron_tick_passed(*collect_lane.cron_of(declared))


def until_asked(event):
    """`event` (true on one tick) as a status that holds until the next request. A request on the tick that sees the event
    does not end it, as that run may have read what was there before."""
    return event.since(AutomationCondition.newly_requested() & ~event)


def once(cause=None, of=JOB):
    """Starts once at each `cause`, and once for what was never built, kept until a request or a materialization answers it.
    Dagster's since_last_handled() also counts the first evaluation, which would never start what was missing before."""
    missing = of(AutomationCondition.newly_missing())
    handled = AutomationCondition.newly_requested() | of(AutomationCondition.newly_updated())
    return (missing if cause is None else missing | cause).since(handled) & idle(of)


def code_changed():
    """An asset's own code version changed: a status, for the event falls on one tick, and a run of the old code in progress
    then would answer it."""
    return (until_asked(AutomationCondition.code_version_changed()) & idle(itself)).with_label("code_changed")


def check(key, name):
    return AssetSelection.checks(AssetCheckKey(key, name))


def check_failed(key, name):
    """The check `name` of `key`, the asset asked, failed."""
    return AutomationCondition.any_checks_match(AutomationCondition.check_failed()).allow(check(key, name))


def at_rest(loads, inputs):
    """Every load above it came to rest: no run of `loads` (a table of each) is in progress, and none of the `inputs` those
    read changed on this tick, whose runs are in progress only by the next. None without one.
    Where a run above ends with nothing changed, a load that waited for it alone and this one are free on the same tick, and
    this one runs again after that load: to know one owes a run takes each one's own inputs, and the trees grew eightfold."""
    moving = ([AutomationCondition.asset_matches(key, AutomationCondition.in_progress()) for key in sorted(loads)]
              + [AutomationCondition.asset_matches(key, AutomationCondition.data_version_changed()) for key in sorted(inputs)])
    return (~functools.reduce(operator.or_, moving)).with_label("at_rest") if moving else None


def load(lane, keys, *, step=False, own_sensor=False, gathered=None, receives=False, above=((), ())):
    """What starts a load whose assets are `keys`: an input's data version changed, its code version changed, or it was never
    built. What else asks:
    - while it waits for its catalog (READY failed), or while its latest run failed and nothing stopped it (NOT_STOPPED): the
      tick of contract collect.waiting_load. The step's own retry covers a short cut, this an outage;
    - a release since the last request, once its failures spent the retry budget (WITHIN_BUDGET);
    - a run that stopped at its time limit before the last of its tables (WITHIN_TIME_LIMIT);
    - its `beat`, of a lane whose answer moves with the day.
    A request answers it, but not what changed by the tick after it: that run may have read what was there before. A
    materialization answers it too, but not one of a run seen in progress, which may have begun before the change.
    With `gathered` (a schedule), its inputs' changes start it together at that tick, not each: its run reads the nation whole
    however little moved. `receives`: it reads a Bronze source whose files a lane lands, and waits while they land. `step`:
    an editions step, which holds none of the checks. `own_sensor`: the condition is on each of its assets,
    not on its job."""
    one = functools.partial(AutomationCondition.asset_matches, keys[0])
    each = itself if own_sensor else JOB
    requested, running = AutomationCondition.newly_requested(), one(AutomationCondition.in_progress())
    changed, code = one(INPUTS_CHANGED), each(AutomationCondition.code_version_changed())
    cut = one(AutomationCondition.any_checks_match(AutomationCondition.check_failed() & AutomationCondition.newly_updated())
              .allow(check(keys[0], WITHIN_TIME_LIMIT))).with_label("cut_off") if keys[1:] else None
    answered = (requested & ~(changed | code)
                | one(AutomationCondition.newly_updated()) & ~(requested | running | (~running).newly_true()))
    if cut is not None:
        answered = answered & ~cut
    answered = answered.with_label("answered")
    if gathered is not None:
        changed = (changed.since(answered) & tick(gathered)).with_label("gathered")
    causes = [each(AutomationCondition.newly_missing()), changed, code, *([] if cut is None else [cut])]
    if "beat" in lane:
        causes.append(tick(lane["beat"]))
    if not step:
        failed, waiting = AutomationCondition.execution_failed(), collect_lane.contract()["collect"]["waiting_load"]
        causes += [(one(failed & ~check_failed(keys[0], NOT_STOPPED) | check_failed(keys[0], READY)) & tick(waiting)
                    ).with_label("waiting"),
                   (one(failed & check_failed(keys[0], WITHIN_BUDGET)) & until_asked(
                       AutomationCondition.asset_matches(RELEASE, AutomationCondition.code_version_changed()))).with_label("released")]
    condition = functools.reduce(operator.or_, causes).since(answered) & idle(one)
    for held in (~one(RECEIVING) if receives else None, at_rest(*above)):
        condition = condition if held is None else condition & held
    return condition.with_label("load")


def unless_paused(settings, cause):
    """What starts a job that keeps the platform itself once at each `cause`, unless its own block of the contract pauses it."""
    return None if settings.get("paused") else once(cause)


def job(name, *, condition=None, **given):
    """A job with what starts it (`condition`, None for a person alone)."""
    with warnings.catch_warnings():
        warnings.filterwarnings("ignore", message=".*automation_condition", category=Warning)
        return define_asset_job(name, automation_condition=condition, **given)


def sensor(name, jobs, platform, status, description, target=None, **given):
    """A sensor that asks the conditions of `jobs`, or, of what keeps one of its own, those of the assets `target`."""
    started = {AssetJobKey(each.name) for each in jobs if getattr(each, "automation_condition", None) is not None}
    return AutomationConditionSensorDefinition(
        name, target=AssetSelection.keys() if target is None else target, default_status=status,
        minimum_interval_seconds=platform["dagster"]["automation"]["minimum_interval_seconds"], description=description,
        **({"asset_job_keys": started} if started else {}), **given)
