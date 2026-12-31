"""A by-PNU lane's way back: `<lane>_rollback` runs the publisher's rollback-<lane>-by-pnu-section-packs with the lane's
own role, keys and pool, so it never moves the manifest beside a bake of the lane.

A rollback holds its lane: the manifest it writes names why and since when, and a bake then ends held (ROLLED_BACK, its
outcome collect_lane.HELD) and publishes nothing, until the same job with `to` release takes the hold off. After either
write the lane's ready check is reported failed, so its waiting tick starts it once within a quarter hour, input changed
or not: a held lane's run says so, which the behind alarm counts its day from, and passes the check, so no tick starts
it again; a released one's bakes whatever changed meanwhile, since a bake compares Gold with the manifest.

It is an op's job and no run of the lane's assets: no condition, sensor or schedule can ask for it, and nothing is
recorded as built. A person starts it through prod-check launch-run (`job` rollback) and names the lane and where it
goes back to (`to`). By default it only says what would change; with `dry_run` false it writes, and only to the history
key a dry run named. It reads no row and bakes nothing: the command writes the manifest and its history alone.

The job of the lane that switches the edition every door answers from (contract collect.serving_edition_lane) also takes
the edition file by hand (the publisher's switch-parcel-edition): `to` first_edition writes the first one (its dry run
compares every table of the last release as it stands now, as the switch will, which takes some minutes of the lane's
size, and is asked again before the next edition's documents are baked), and `to` the edition before the one in service,
which a dry run to previous_edition names, puts that one back in service for every door at once. The lane then ends held
in the same way, and leaves the edition it was taken back from alone until the next release of the places, or until `to`
release_edition: its next run compares that edition again and puts it in service.

Until the front door reads the work store, that job also copies the documents in service there from R2, once: `to`
copy_served, whose dry run counts what is still to copy and, after the copy, holds every file to the one it is of."""

import re

from foundation_dagster import collect_lane

ROLLBACK = "rollback"
# `to`: the newest state before the live one the lane still holds. A dry run finds it; a rollback names its key.
PREVIOUS = "previous"
# `to`: no state, but the live one without its hold.
RELEASE = "release"
# `to`: of the edition file, the publisher's words (by_pnu_bake_lane/switch.rs); an edition is named by its month and the
# release of the places it is built from.
FIRST_EDITION, PREVIOUS_EDITION, RELEASE_EDITION = "first_edition", "previous_edition", "release_edition"
EDITION = re.compile(r"[0-9]{6}-[0-9]+\Z")
# shortcut: the documents' one copy to the work store (served_copy.rs); goes once the front door reads there.
COPY_SERVED = "copy_served"
# The summary field, and the materialization's, that says why a held lane's run baked nothing.
ROLLED_BACK = "rolled_back"
ARGUMENTS = {"lane", "job", "reason", "to", "dry_run"}


def of_the_edition(to):
    """Whether `to` is of the edition file, or of what every lane serves, not of the lane's own manifest."""
    return isinstance(to, str) and (to in (FIRST_EDITION, PREVIOUS_EDITION, RELEASE_EDITION, COPY_SERVED)
                                    or EDITION.match(to) is not None)


def launch_entry(lane, args, platform):
    """The launch entry of a by-PNU lane's rollback (contract checks.launch.rollback), or None for any other launch."""
    held = platform["collect"]["lanes"].get(lane, {})
    if args.get("job") != ROLLBACK or held.get("command") != collect_lane.BAKE_COMMAND \
            or of_the_edition(args.get("to")) and lane != platform["collect"]["serving_edition_lane"]:
        return None
    return {"scope": "whole", "jobs": [ROLLBACK], "max_cost_usd": platform["checks"]["launch"][ROLLBACK]["max_cost_usd"]}


def op_config(to, dry_run=True, reason=None):
    """The op's config for `to`; ValueError when it is not one a rollback takes."""
    if not isinstance(to, str) or not to.strip():
        raise ValueError(f"to is where the lane goes back to: {PREVIOUS}, or the manifest history key a dry run named; "
                         f"or {RELEASE}, to let a rolled-back lane publish again")
    if not isinstance(reason, str) or not reason.strip():
        raise ValueError("reason is why: a rollback's hold names it")
    if not isinstance(dry_run, bool):
        raise ValueError("dry_run is true or false")
    if to in (PREVIOUS, PREVIOUS_EDITION) and not dry_run:
        raise ValueError(f"a rollback names what its dry run printed (the manifest history key rollback_to, or the "
                         f"edition), not {to}")
    return {"to": to, "dry_run": dry_run, "reason": reason.strip()}


def run_config(lane, args, rollback):
    """launch-run's run config: a rollback's from its arguments and no other's, else empty."""
    if not rollback:
        if {"to", "dry_run"} & set(args):
            raise ValueError(f"to and dry_run are a by-PNU lane's rollback's (job {ROLLBACK})")
        return {}
    if not set(args) <= ARGUMENTS:
        raise ValueError(f"a rollback takes {sorted(ARGUMENTS)}, not {sorted(set(args) - ARGUMENTS)}")
    return {"ops": {f"{lane}_roll_back": {"config": op_config(args.get("to"), args.get("dry_run", True), args.get("reason"))}}}


def command_of(lane, to, dry_run, reason):
    """(the publisher's command, its settings) of the rollback of collect lane `lane`."""
    if of_the_edition(to):
        return "switch-parcel-edition", {f"{lane['env_prefix']}_EDITION_TO": to,
                                         f"{lane['env_prefix']}_EDITION_DRY_RUN": str(dry_run).lower()}
    name = lane["environment"]["LANE"]
    prefix = f"FOUNDATION_PLATFORM_{name.upper().replace('-', '_')}_BY_PNU_SERVING"
    target = {PREVIOUS: {"ROLLBACK_TO_PREVIOUS_PACK_STATE": "true"}, RELEASE: {"ROLLBACK_RELEASE": "true"}}.get(
        to, {"ROLLBACK_TO_MANIFEST_KEY": to})
    settings = {"CONFIRM_PUBLISH": "true", "OUTPUT_STORAGE_DRIVER": "s3", "ROLLBACK_DRY_RUN": str(dry_run).lower(),
                "ROLLBACK_REASON": reason, **target}
    return f"rollback-{name}-by-pnu-section-packs", {f"{prefix}_{key}": value for key, value in settings.items()}


def rollback_job(job_id, lane, platform, job_list, launcher, ready):
    from dagster import AssetCheckEvaluation, Field, job, op

    @op(name=f"{job_id}_roll_back", pool=collect_lane.pool(job_id, lane, platform),
        config_schema={"to": str, "dry_run": Field(bool, default_value=True), "reason": str})
    def roll_back(context):
        import boto3

        launch = launcher(context, platform, None, None, checks=False)
        try:
            command, settings = command_of(lane, **op_config(**context.op_config))
            collect_lane.collect(
                job_id, context.run.run_id, boto3.client("secretsmanager", region_name=platform["region"]),
                boto3.client("ssm", region_name=platform["region"]),
                boto3.client("lambda", region_name=platform["region"]), context.log.info,
                lambda argv, env: launch([*argv[:-1], command], {**env, **settings}))
        except (ValueError, collect_lane.NotReady, collect_lane.RunFailed) as error:
            raise collect_lane.deterministic_failure(context, f"{job_id} rollback: {error}") from None
        # The first edition file changes nothing a run would do now: each lane builds its part when it is next asked for.
        # Nor does the copy: every list says what it said.
        if not context.op_config["dry_run"] and context.op_config["to"] not in (FIRST_EDITION, COPY_SERVED):
            context.instance.report_runless_asset_event(AssetCheckEvaluation(
                asset_key=ready.asset_key, check_name=ready.name, passed=False,
                metadata={"waits for": f"the run after what it serves was moved by hand (run {context.run.run_id})"}))

    @job(name=f"{job_id}_{ROLLBACK}", run_tags=collect_lane.run_tags(platform, job_id, lane, job_list),
         description=f"Moves the served manifest of {job_id} back to a state its history holds and holds the lane there, or "
                     "releases it, by hand; by default only says what would change.")
    def rollback():
        roll_back()

    return rollback


def jobs(lanes, platform, job_list, launcher, ready_of):
    """The rollback jobs of the by-PNU bakes among `lanes`; `launcher` is lanes.pipes_launcher, `ready_of` gives a lane's
    ready check by its job id."""
    return [rollback_job(job_id, lane, platform, job_list, launcher, ready_of(job_id)) for job_id, lane in sorted(lanes.items())
            if lane["command"] == collect_lane.BAKE_COMMAND]
