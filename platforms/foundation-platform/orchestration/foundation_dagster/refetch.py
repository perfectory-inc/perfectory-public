"""A run a person starts that downloads again the files its lane's ledger holds (prod-check launch-run `refetch`): the
provider swapped a file's bytes under the same number and date, which the daily run passes over. Other bytes land as a
new object beside the held one, the same bytes write nothing. No tag, no switch: a run by its automation never has it."""

from foundation_dagster import collect_lane

TAG = "perfectory-platform/refetch"
# The commands whose own run (not a files run) reads the switch.
COMMANDS = ("collect-vworld-parcel-number-change",)


def environment(lane, tags):
    """The publisher's switch for a run of `lane` that carries the tag, else nothing."""
    return {collect_lane.env_name("BRONZE_FORCE_REFETCH"): "1"} if tags.get(TAG) and lane["command"] in COMMANDS else {}
