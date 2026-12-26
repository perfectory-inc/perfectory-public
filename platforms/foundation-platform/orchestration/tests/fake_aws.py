"""boto3 for the tests that run a Dagster step without AWS."""

from __future__ import annotations

import contextlib
import sys
from unittest import mock


@contextlib.contextmanager
def fake_module(name, stand_in):
    """Module `name` as `stand_in` while a step runs, and only it put back after: mock.patch.dict(sys.modules) would also
    drop each module the step imported first, and Dagster imports some lazily, whose serdes classes refuse a second import
    ("Multiple deserializers registered"): which test failed then hung on the order the runner gave them."""
    before = sys.modules.get(name)
    sys.modules[name] = stand_in
    try:
        yield
    finally:
        if before is None:
            sys.modules.pop(name, None)
        else:
            sys.modules[name] = before


def fake_boto3():
    return fake_module("boto3", mock.MagicMock())
