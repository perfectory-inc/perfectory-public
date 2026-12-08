# Fixture for tools/semgrep/rules/subprocess-output-is-redacted.yml (`opengrep scan --test`). Not executed.
import hashlib
import json
import logging
import subprocess
import sys

from redact import redact


def run():
    return subprocess.run(["aws", "sts", "get-session-token"], capture_output=True, text=True, check=False)


def the_incident():
    result = run()
    # ruleid: subprocess-output-is-redacted
    raise SystemExit(f"aws failed: {result.stderr.strip()}")


def the_output_as_the_exception():
    result = run()
    # ruleid: subprocess-output-is-redacted
    raise RuntimeError(result.stderr)


def built_first_raised_later():
    result = run()
    # ruleid: subprocess-output-is-redacted
    message = f"tofu exited {result.returncode}: {result.stderr[-400:]}"
    raise RuntimeError(message)


def printed():
    result = run()
    # ruleid: subprocess-output-is-redacted
    print(f"aws said {result.stdout}", file=sys.stderr)


def written():
    result = run()
    # ruleid: subprocess-output-is-redacted
    sys.stderr.write(result.stderr)


def logged():
    result = run()
    # ruleid: subprocess-output-is-redacted
    logging.getLogger(__name__).warning("aws: %s", result.stderr)


def sliced():
    result = run()
    # ruleid: subprocess-output-is-redacted
    raise SystemExit(f"aws failed: {result.stderr.strip()[-400:]}")


def a_failure_helper(fail):
    result = run()
    # ruleid: subprocess-output-is-redacted
    raise fail(f"gh api failed: {(result.stderr or result.stdout).strip()}")


def streamed(log):
    result = run()
    for line in result.stdout.splitlines():
        # ruleid: subprocess-output-lines-are-redacted
        log(line)


def streamed_to_a_logger():
    process = subprocess.Popen(["publisher"], stdout=subprocess.PIPE, text=True)
    for line in process.stdout:
        # ruleid: subprocess-output-lines-are-redacted
        logging.getLogger(__name__).info(line.rstrip())


def streamed_redacted(log):
    result = run()
    for line in result.stdout.splitlines():
        # ok: subprocess-output-lines-are-redacted
        log(redact(line))


def lines_parsed():
    result = run()
    # ok: subprocess-output-lines-are-redacted
    return [line.strip() for line in result.stdout.splitlines() if line.strip()]


def redacted():
    result = run()
    # ok: subprocess-output-is-redacted
    raise SystemExit(f"aws failed: {redact(result.stderr).strip()}")


def redacted_and_written():
    result = run()
    # ok: subprocess-output-is-redacted
    sys.stderr.write(redact(result.stderr))


def redacted_either():
    result = run()
    # ok: subprocess-output-is-redacted
    raise RuntimeError(f"aws failed: {redact(result.stderr or result.stdout)}")


def parsed():
    result = run()
    # ok: subprocess-output-is-redacted
    digest = "sha256:" + hashlib.sha256(result.stdout.encode()).hexdigest()
    # ok: subprocess-output-is-redacted
    named = f"sha256:{hashlib.sha256(result.stdout.encode()).hexdigest()}"
    # ok: subprocess-output-is-redacted
    identity = json.loads(result.stdout)
    # ok: subprocess-output-is-redacted
    print("the command ran", file=sys.stderr)
    return digest, named, identity
