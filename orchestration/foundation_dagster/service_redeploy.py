"""A service whose tasks take at start what a lane's run left gets a new deployment after that run (coordinator
2026-12-21: the data API's copy; no reload inside the service).

The lane's contract entry names it (`redeploys`: `service`, a reference to the service's name, and `on`, the run
summary's fields any of which the run fills when it left something new). Its old task answers until the new one is healthy (the
service's minimum healthy 100%, infra/aws).

Dagster-free: the default CI runner's tests (test_aws_*) import it."""

from foundation_dagster import collect_lane


def after(platform, lane, report, ecs_client=None):
    """Starts the service's new deployment when the run left something new; its name, or None when nothing is owed."""
    redeploys = lane.get("redeploys")
    if redeploys is None or report is None or not any((report.summary or {}).get(field) for field in redeploys["on"]):
        return None
    if ecs_client is None:
        import boto3

        ecs_client = boto3.client("ecs", region_name=platform["region"])
    service = collect_lane.contract_value(redeploys["service"])
    ecs_client.update_service(cluster=platform["ecs"]["cluster"], service=service, forceNewDeployment=True)
    return service
