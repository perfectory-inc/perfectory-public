"""The code location's one Component (root ADR-0663 2026-12-18 note): the lanes stay in the platform contract's
collect.lanes, never split into a YAML each, and ContractLanes builds their assets, checks, sensors, jobs and schedules
from it as lanes.definitions does."""

import dagster as dg

from foundation_dagster import lanes


class ContractLanes(dg.Component, dg.Resolvable, dg.Model):
    """Every lane of config/aws-platform.contract.json collect.lanes, and the location's shared definitions."""

    def build_defs(self, context: dg.ComponentLoadContext) -> dg.Definitions:
        return lanes.definitions()
