"""boto3 for the tests that run a Dagster step without AWS."""

from __future__ import annotations

import contextlib
import sys
from unittest import mock


@contextlib.contextmanager
def fake_boto3():
    """boto3 as a mock while a step runs, and only it put back after: mock.patch.dict(sys.modules) would also drop each
    module the step imported first, and Dagster imports some lazily, whose serdes classes refuse a second import
    ("Multiple deserializers registered"): which test failed then hung on the order the runner gave them."""
    before = sys.modules.get("boto3")
    sys.modules["boto3"] = mock.MagicMock()
    try:
        yield
    finally:
        if before is None:
            sys.modules.pop("boto3", None)
        else:
            sys.modules["boto3"] = before
