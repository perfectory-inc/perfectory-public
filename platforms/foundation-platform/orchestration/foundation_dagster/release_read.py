"""prod-check release-read: every Dagster webserver holds the code of the image a deploy put on the code server. A run
launch-run or the console starts takes the image the webserver read, not the one deployed (2026-12-24: a deploy was
green, and the runs after it took the release before). Its own module because prod_check.py is at the file line limit."""

# The release asset's code version is the image its code server runs (lanes.RELEASE).
QUERY = """query Release { assetNodes(assetKeys: [{path: ["release"]}]) { opVersion } }"""
# A webserver reads a new code server by itself once the old one has stopped: five minutes for it to load the lanes.
ASKED, EVERY_SECONDS = 20, 15


def webservers(context):
    """Each running webserver task's address (no DNS name of its own; contract scaling may run several)."""
    ecs, cluster = context.client("ecs"), context.env["CHECK_CLUSTER"]
    tasks = ecs.list_tasks(cluster=cluster, serviceName=context.env["CHECK_WEBSERVER_SERVICE"], desiredStatus="RUNNING")["taskArns"]
    return [f"http://{detail['value']}:{context.env['CHECK_WEBSERVER_PORT']}/graphql"
            for task in (ecs.describe_tasks(cluster=cluster, tasks=tasks)["tasks"] if tasks else [])
            for attachment in task.get("attachments", []) for detail in attachment.get("details", [])
            if detail["name"] == "privateIPv4Address"]


def rows(image, context, graphql, unfinished):
    """One row once every webserver holds `image`; `unfinished`, raised, when one still does not."""
    held = None
    for _ in range(ASKED):
        try:
            held = [node["opVersion"] for url in webservers(context)
                    for node in graphql(context, QUERY, {}, url).get("assetNodes") or [{"opVersion": None}]]
        except unfinished as reason:
            held = str(reason)
        if held and set(held) == {image}:
            yield {"image": image, "webservers": len(held)}
            return
        context.sleep(EVERY_SECONDS)
    raise unfinished(f"the Dagster webserver holds {held}, not {image}: launch-run and the console start runs from what it "
                     "holds. Reload the code location in Dagster's Deployment page")
