"""The AWS code location's entry, as dg loads a project: the components of the defs folder (defs/), today the one
ContractLanes (components.py), which makes every lane of the platform contract (lanes.py)."""

import pathlib

import dagster as dg

defs = dg.load_from_defs_folder(project_root=pathlib.Path(__file__).resolve().parents[1])
