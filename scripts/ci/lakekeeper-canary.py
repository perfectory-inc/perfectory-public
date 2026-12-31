#!/usr/bin/env python3
"""The Lakekeeper upgrade canary on a CI runner: the pinned catalog, OpenFGA and PostgreSQL with a
mock OIDC issuer as containers of one run, our reconciler from the release's code-location image, and the dev probes
(platforms/foundation-platform/infra/aws-lakekeeper/probes) as its steps. Nothing outlives the run.

    lakekeeper-canary.py up --commit <sha> --run <id>      start everything, reconcile, write the run's state
    lakekeeper-canary.py step <principal> <step> [args...]  one canary step (canary.sh calls this, PROBE_RUNNER)
    lakekeeper-canary.py down                               remove the containers and the run's R2 prefix

The run's work directory is LAKEKEEPER_CANARY_WORK (its state, the per-run secrets, the logs T22 scans). The R2
credential is LAKEKEEPER_CANARY_R2_CREDENTIAL (`<account id>:<access key id>:<secret access key>:<token>`, the canary
role's one secret, infra/aws-ci canary.tf), never written to the work directory. Settings mirror the stack
(infra/aws-lakekeeper: catalog.tf, authz.tf, reconciler.tf, probes.tf) with the canary contract's values
(config/lakekeeper-canary.contract.json); the issuer is navikt/mock-oauth2-server minting Cognito-shaped tokens.
What it prints: names, container states and the probes' own result lines; never a secret, a token or a log line.
"""

from __future__ import annotations

import argparse
import base64
import gzip
import json
import os
import pathlib
import secrets
import subprocess
import sys
import time
import urllib.error
import urllib.request

# The shared redaction of what a subprocess printed (orchestration/redaction/redact.py, W130).
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[2] / "platforms/foundation-platform/orchestration/redaction"))
from redact import redact  # noqa: E402

# The one copy of the code that signs R2 temporary credentials (the AWS credential vendor's module).
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[2] / "platforms/foundation-platform/infra/aws/r2-vend"))
import r2_credentials  # noqa: E402

ROOT = pathlib.Path(__file__).resolve().parents[2]
PLATFORM = ROOT / "platforms" / "foundation-platform"
CONTRACT = PLATFORM / "config" / "lakekeeper-canary.contract.json"
PROD_CONTRACT = PLATFORM / "config" / "lakekeeper-prod.contract.json"
PLATFORM_CONTRACT = PLATFORM / "config" / "aws-platform.contract.json"
STACK = PLATFORM / "infra" / "aws-lakekeeper"
RELEASE_IMAGES = ROOT / "scripts" / "deploy" / "aws-release-images.py"
PUBLISHER = "/opt/foundation-platform/release/foundation-outbox-publisher"
R2_ENV = "LAKEKEEPER_CANARY_R2_CREDENTIAL"
WORK_ENV = "LAKEKEEPER_CANARY_WORK"
ISSUER_PORT = 8080
# A role's ARN up to its name, under a path as the lanes' run roles are.
ROLE = "arn:aws:iam::000000000000:role/run/"
# Every image is in the engine before a container starts (scripts/ci/docker-pull.sh, which tries again): on 2026-12-28 the
# first probe fetched its own, and one refused fetch failed the canary.
NO_PULL = "--pull=never"
DATABASE_ROOT = "/trust/ca.pem"
# The containers of a run, by role: each one's network alias is its role.
ROLES = ("postgres", "authz", "issuer", "catalog")


def contract() -> dict:
    return json.loads(CONTRACT.read_text(encoding="utf-8"))


def prod_authz() -> dict:
    """OpenFGA as prod runs it: its size and its request deadline."""
    return json.loads(PROD_CONTRACT.read_text(encoding="utf-8"))["authz"]


def fail(message: str) -> SystemExit:
    return SystemExit(f"FAIL lakekeeper-canary: {message}")


def mask(values: list[str]) -> None:
    """In GitHub Actions, hide each value from the log before anything else can print it."""
    if os.environ.get("GITHUB_ACTIONS") == "true":
        for value in values:
            if value:
                print(f"::add-mask::{value}", flush=True)


def docker(*args: str, stdin: str | None = None, env: dict | None = None, quiet: bool = False) -> str:
    result = subprocess.run(["docker", *args], input=stdin, capture_output=True, text=True, encoding="utf-8",
                            env=env, check=False)
    if result.returncode != 0:
        # Docker's own error names the command and the container, never an environment value we passed.
        raise fail(f"docker {args[0]} {args[1] if len(args) > 1 else ''} failed ({result.returncode})"
                   + ("" if quiet else f": {redact(result.stderr).strip()[:400]}"))
    return result.stdout


# --- what a run is ---------------------------------------------------------------------------------------


def names(run: str) -> dict:
    return {"network": f"lkc-{run}", **{role: f"lkc-{run}-{role}" for role in ROLES}}


def warehouse(c: dict, run: str) -> dict:
    """The contract's warehouse with the run in its key prefix; the probes and the reconciler read this shape."""
    block = {key: value for key, value in c["warehouse"].items() if key != "reason"}
    block["key_prefix"] = block["key_prefix"].replace("<run>", run)
    return block


def client_id(name: str) -> str:
    """A principal's client id at the mock issuer: its name in letters and digits only, the shape of a Cognito app
    client's id. T9 puts the id and the secret into DuckDB's CREATE SECRET text and refuses any other character
    (probes/probe.py step_lake_duckdb); 2026-12-02 run 46815912407 failed T9 on `lane-a`."""
    return "".join(character for character in name if character.isalnum())


def run_secrets(c: dict) -> dict:
    """Made per run and kept in the run's work directory only: the databases' passwords, the catalog's encryption key,
    OpenFGA's pre-shared key and each principal's client secret (the mock does not check them; T22 looks for them).
    A client secret is hex, letters and digits like a Cognito app client's (T9, client_id)."""
    return {
        "master": secrets.token_urlsafe(24),
        "catalog_db": secrets.token_urlsafe(24),
        "authz_db": secrets.token_urlsafe(24),
        "encryption_key": secrets.token_urlsafe(48),
        "authz_key": secrets.token_urlsafe(32),
        "clients": {name: secrets.token_hex(24) for name in c["identity"]["principals"]},
    }


def issuer_url(c: dict, name: str = "issuer_id") -> str:
    """The mock's issuer that mints as Cognito does (`issuer_id`), or as AWS does for a role (`role_issuer_id`)."""
    return f"http://issuer:{ISSUER_PORT}/{c['identity'][name]}"


def is_role(c: dict, principal: str) -> bool:
    return c["identity"]["principals"][principal].get("role", False)


def user_id(c: dict, principal: str) -> str:
    """The principal as Lakekeeper names it: `oidc~<client id>`, or `aws~<role ARN>` for a role."""
    return f"aws~{ROLE}{client_id(principal)}" if is_role(c, principal) else f"oidc~{client_id(principal)}"


def identity_environment(c: dict, principal: str) -> dict:
    """Where the principal asks for its token and what for: a role's token is for one audience, a client's of one scope."""
    identity, role = c["identity"], is_role(c, principal)
    return {"TOKEN_URL": f"{issuer_url(c, 'role_issuer_id' if role else 'issuer_id')}/token",
            "SCOPE": identity["audience"] if role else identity["scope"], "OTHER_SCOPE": identity["other_scope"]}


def catalog_url(c: dict) -> str:
    return f"http://catalog:{c['catalog']['port']}"


def issuer_config(c: dict) -> dict:
    """navikt/mock-oauth2-server JSON_CONFIG: a client-credentials token of Cognito's shape (sub and client_id the
    client, token_use access, scope the scope asked for), and one of the shape AWS gives a role (sts GetWebIdentityToken:
    sub the role's ARN, aud the audience asked for)."""
    def issuer(name: str, seconds: int, claims: dict) -> dict:
        return {"issuerId": c["identity"][name], "tokenExpiry": seconds,
                "requestMappings": [{"requestParam": "grant_type", "match": "client_credentials", "claims": claims}]}

    return {"interactiveLogin": False, "tokenCallbacks": [
        issuer("issuer_id", c["identity"]["token_minutes"] * 60, {"sub": "${clientId}", "client_id": "${clientId}", "token_use": "access", "scope": "${scope}"}),
        issuer("role_issuer_id", c["identity"]["role_token_seconds"], {"sub": f"{ROLE}${{clientId}}", "aud": ["${scope}"]}),
    ]}


def declared(c: dict, role: bool = False) -> list[str]:
    """The client ids of the declared clients, or the ARNs of the declared roles."""
    return sorted(f"{ROLE}{client_id(name)}" if role else client_id(name)
                  for name, principal in c["identity"]["principals"].items() if principal["declared"] and is_role(c, name) == role)


def catalog_settings(c: dict, s: dict) -> dict:
    """The catalog's environment: catalog.tf's catalog_settings with this run's addresses and the mock issuer."""
    return {
        "LAKEKEEPER__PG_HOST_W": "postgres",
        "LAKEKEEPER__PG_PORT": "5432",
        "LAKEKEEPER__PG_USER": "lakekeeper",
        "LAKEKEEPER__PG_DATABASE": "lakekeeper",
        "LAKEKEEPER__PG_PASSWORD": s["catalog_db"],
        "LAKEKEEPER__PG_SSL_MODE": "verify-full",
        "LAKEKEEPER__PG_SSL_ROOT_CERT": DATABASE_ROOT,
        "LAKEKEEPER__PG_READ_POOL_CONNECTIONS": str(c["catalog"]["read_pool_connections"]),
        "LAKEKEEPER__PG_WRITE_POOL_CONNECTIONS": str(c["catalog"]["write_pool_connections"]),
        "LAKEKEEPER__PG_ENCRYPTION_KEY": s["encryption_key"],
        "LAKEKEEPER__LISTEN_PORT": str(c["catalog"]["port"]),
        "LAKEKEEPER__BASE_URI": catalog_url(c),
        "LAKEKEEPER__AUTHZ_BACKEND": "openfga",
        "LAKEKEEPER__OPENFGA__ENDPOINT": f"http://authz:{c['authz']['grpc_port']}",
        "LAKEKEEPER__OPENFGA__API_KEY": s["authz_key"],
        "LAKEKEEPER__OPENID_PROVIDER_URI": issuer_url(c),
        "LAKEKEEPER__OPENID_SUBJECT_CLAIM": "sub",
        "LAKEKEEPER__OPENID_SCOPE": c["identity"]["scope"],
        "LAKEKEEPER__OPENID_REQUIRED_CLAIMS__TOKENUSE__CLAIM": "token_use",
        "LAKEKEEPER__OPENID_REQUIRED_CLAIMS__TOKENUSE__ANY_OF": "[access]",
        "LAKEKEEPER__OPENID_REQUIRED_CLAIMS__CLIENT__CLAIM": "client_id",
        "LAKEKEEPER__OPENID_REQUIRED_CLAIMS__CLIENT__ANY_OF": f"[{', '.join(declared(c))}]",
        "LAKEKEEPER__OPENID_DISPLAY_NAME_TEMPLATE": "machine {client_id}",
        "LAKEKEEPER__OPENID_PROVIDERS__AWS__URI": issuer_url(c, "role_issuer_id"),
        "LAKEKEEPER__OPENID_PROVIDERS__AWS__AUDIENCE": c["identity"]["audience"],
        "LAKEKEEPER__OPENID_PROVIDERS__AWS__SUBJECT_CLAIMS": "sub",
        "LAKEKEEPER__OPENID_PROVIDERS__AWS__REQUIRED_CLAIMS__ROLE__CLAIM": "sub",
        "LAKEKEEPER__OPENID_PROVIDERS__AWS__REQUIRED_CLAIMS__ROLE__ANY_OF": f"[{', '.join(declared(c, role=True))}]",
        "LAKEKEEPER__OPENID_PROVIDERS__AWS__DISPLAY_NAME_TEMPLATE": "role {sub}",
        "LAKEKEEPER__SERVE_SWAGGER_UI": "false",
        "LAKEKEEPER__UI__ENABLE_SURVEYS": "false",
        "RUST_LOG": "info",
    }


def authz_datastore(s: dict) -> dict:
    return {
        "OPENFGA_DATASTORE_ENGINE": "postgres",
        "OPENFGA_DATASTORE_URI": f"postgres://postgres:5432/openfga?sslmode=verify-full&sslrootcert={DATABASE_ROOT}",
        "OPENFGA_DATASTORE_USERNAME": "openfga",
        "OPENFGA_DATASTORE_PASSWORD": s["authz_db"],
        "OPENFGA_LOG_FORMAT": "json",
        "OPENFGA_LOG_LEVEL": "warn",
    }


def authz_settings(c: dict, s: dict) -> dict:
    """OpenFGA's environment: authz.tf's with this run's database and key."""
    return {
        **authz_datastore(s),
        "OPENFGA_GRPC_ADDR": f"0.0.0.0:{c['authz']['grpc_port']}",
        "OPENFGA_HTTP_ENABLED": "false",
        "OPENFGA_PLAYGROUND_ENABLED": "false",
        "OPENFGA_AUTHN_METHOD": "preshared",
        "OPENFGA_AUTHN_PRESHARED_KEYS": s["authz_key"],
        "OPENFGA_DATASTORE_MAX_OPEN_CONNS": str(c["authz"]["max_open_connections"]),
        "OPENFGA_DATASTORE_MAX_IDLE_CONNS": str(c["authz"]["max_idle_connections"]),
        "OPENFGA_DATASTORE_MIN_OPEN_CONNS": str(c["authz"]["min_open_connections"]),
        "OPENFGA_REQUEST_TIMEOUT": f"{prod_authz()['request_timeout_seconds']}s",
        "OPENFGA_CACHE_CONTROLLER_ENABLED": "true",
        "OPENFGA_CHECK_QUERY_CACHE_ENABLED": "true",
        "OPENFGA_CHECK_ITERATOR_CACHE_ENABLED": "true",
    }


def declaration(c: dict, run: str) -> dict:
    """The reconciler's declaration: reconciler.tf's, with Lakekeeper's names for the mock's principals."""
    return {
        "warehouse": warehouse(c, run),
        "tables": c["reconciler"]["tables"],
        "lanes": {user_id(c, lane): grants for lane, grants in c["reconciler"]["lanes"].items()},
        "operator": user_id(c, c["identity"]["operator"]),
        "drift": c["reconciler"]["drift"],
    }


def probe_environment(c: dict, s: dict, run: str, principal: str) -> dict:
    """A probe's environment: probes.tf's probe_environment and its per-principal part."""
    identity = c["identity"]
    return {
        "CATALOG_URL": catalog_url(c),
        **identity_environment(c, principal),
        "PRINCIPALS": json.dumps({name: user_id(c, name) for name in identity["principals"]}),
        "WAREHOUSE": json.dumps(warehouse(c, run)),
        "PRINCIPAL": principal,
        "DECLARED": "true" if identity["principals"][principal]["declared"] else "false",
        "CLIENT_ID": client_id(principal),
        "CLIENT_SECRET": s["clients"][principal],
    }


def secret_values(s: dict) -> dict:
    """What T22 looks for in the logs, by name (probes/log-scan.sh SECRET_<NAME>)."""
    return {
        "SECRET_CATALOG_DATABASE": s["catalog_db"],
        "SECRET_AUTHZ_DATABASE": s["authz_db"],
        "SECRET_CATALOG_KEY": s["encryption_key"],
        "SECRET_AUTHZ_KEY": s["authz_key"],
        "SECRET_MASTER": s["master"],
        **{f"SECRET_CLIENT_{name.upper().replace('-', '_')}": value for name, value in s["clients"].items()},
    }


def env_args(values: dict) -> list[str]:
    """`-e NAME` for each value: docker reads the value from its own environment, never from its command line."""
    return [argument for name in sorted(values) for argument in ("-e", name)]


def with_env(values: dict) -> dict:
    return {**os.environ, **values}


def r2_parts() -> tuple[str, str, str]:
    value = os.environ.get(R2_ENV, "")
    parts = value.split(":")
    if len(parts) != 4 or not all(parts[:3]):
        raise fail(f"{R2_ENV} is not <account id>:<access key id>:<secret access key>:<token>")
    mask([value, *parts])
    return parts[0], parts[1], parts[2]


# --- the run's state --------------------------------------------------------------------------------------


def work() -> pathlib.Path:
    directory = os.environ.get(WORK_ENV)
    if not directory:
        raise fail(f"{WORK_ENV} is not set")
    path = pathlib.Path(directory)
    path.mkdir(parents=True, exist_ok=True)
    return path


def load_state() -> dict:
    state = json.loads((work() / "state.json").read_text(encoding="utf-8"))
    mask([value for value in secret_values(state["secrets"]).values()])
    return state


def save_state(state: dict) -> None:
    path = work() / "state.json"
    path.write_text(json.dumps(state), encoding="utf-8")
    path.chmod(0o600)


# --- up --------------------------------------------------------------------------------------------------


def code_location_image(commit: str) -> str:
    """The release's code-location image by digest, after aws-release-images.py has verified the record."""
    out = work() / "release.tfvars.json"
    if subprocess.run([sys.executable, str(RELEASE_IMAGES), commit, "--out", str(out)], check=False).returncode != 0:
        raise fail(f"the images of {commit} are not verified")
    return json.loads(out.read_text(encoding="utf-8"))["dagster_image"]


def wait_until(what: str, ready, seconds: int = 120) -> None:
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        if ready():
            print(f"lakekeeper-canary: {what} is ready", flush=True)
            return
        time.sleep(2)
    raise fail(f"{what} was not ready in {seconds} s")


def http_ok(url: str) -> bool:
    try:
        with urllib.request.urlopen(url, timeout=5) as response:
            return 200 <= response.status < 300
    except (urllib.error.URLError, OSError):
        return False


def published(container: str, port: int) -> str:
    return docker("port", container, str(port)).splitlines()[0].replace("0.0.0.0", "127.0.0.1").strip()


def up(commit: str, run: str) -> int:
    c = contract()
    n = names(run)
    s = run_secrets(c)
    mask(list(secret_values(s).values()))
    state = {"run": run, "names": n, "secrets": s, "image": code_location_image(commit)}
    save_state(state)
    fetched = [*(image for role, image in c["images"].items() if role != "reason"), state["image"]]
    if subprocess.run(["bash", (ROOT / "scripts" / "ci" / "docker-pull.sh").as_posix(), *fetched], check=False).returncode != 0:
        raise fail("the run's images could not be fetched")
    docker("network", "create", n["network"])
    r2_parts()
    stand(work(), c, n, s, state["image"], declaration(c, run), os.environ[R2_ENV])
    return 0


def database_certificate(directory: pathlib.Path) -> None:
    """A root of this run's own (ca.pem) and the certificate it signs for the database (db.pem, db.key)."""
    def openssl(*args: str) -> None:
        subprocess.run(["openssl", *args], cwd=directory, check=True, capture_output=True)

    openssl("req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "2", "-subj", "/CN=canary", "-keyout", "ca.key", "-out", "ca.pem")
    openssl("req", "-newkey", "rsa:2048", "-nodes", "-subj", "/CN=postgres", "-keyout", "db.key", "-out", "db.csr")
    (directory / "db.ext").write_text("subjectAltName=DNS:postgres", encoding="ascii")
    openssl("x509", "-req", "-in", "db.csr", "-CA", "ca.pem", "-CAkey", "ca.key", "-CAcreateserial", "-days", "2",
            "-extfile", "db.ext", "-out", "db.pem")
    for name in ("ca.pem", "db.pem"):
        (directory / name).chmod(0o644)


def stand(directory: pathlib.Path, c: dict, n: dict, s: dict, image: str, declared_lake: dict, r2_credential: str, trust: tuple = ()) -> None:
    """The databases, OpenFGA, the issuer and the catalog of a run on the network it names, and in the catalog what the
    reconciler of the release's `image` makes of `declared_lake`. `trust`: docker's arguments that give a container
    another certificate authority (e2e/lanes/run.py, whose R2 is a stand-in's); none for the canary. `directory` keeps
    the database's certificate."""
    database_certificate(directory)
    root = ("--volume", f"{directory / 'ca.pem'}:{DATABASE_ROOT}:ro")
    images = c["images"]
    network = ["--network", n["network"]]
    # The server refuses a key that is not its own user's.
    docker("run", NO_PULL, "-d", "--name", n["postgres"], *network, "--network-alias", "postgres",
           "--volume", f"{directory / 'db.pem'}:/trust/db.pem:ro", "--volume", f"{directory / 'db.key'}:/trust/db.key:ro",
           *env_args({"POSTGRES_PASSWORD": s["master"]}), "--entrypoint", "sh", images["postgres"], "-c",
           "install -o postgres -m 600 /trust/db.key /db.key && exec docker-entrypoint.sh postgres"
           " -c ssl=on -c ssl_cert_file=/trust/db.pem -c ssl_key_file=/db.key", env=with_env({"POSTGRES_PASSWORD": s["master"]}))
    # By its address: the server its image starts first, to initialise itself, answers on the socket alone and stops.
    wait_until("postgres", lambda: subprocess.run(["docker", "exec", n["postgres"], "pg_isready", "-U", "postgres", "-h", "127.0.0.1"],
                                                  capture_output=True, check=False).returncode == 0)
    # The stack's own bootstrap SQL makes the two logins and databases, as on RDS.
    bootstrap = {"PGUSER": "postgres", "PGDATABASE": "postgres", "CATALOG_USER": "lakekeeper", "CATALOG_DB": "lakekeeper",
                 "CATALOG_LIMIT": "40", "CATALOG_PASSWORD": s["catalog_db"], "AUTHZ_USER": "openfga", "AUTHZ_DB": "openfga",
                 "AUTHZ_LIMIT": "40", "AUTHZ_PASSWORD": s["authz_db"]}
    # As the task reads it (database.tf): the function that sets a password first.
    sql = "".join(path.read_text(encoding="utf-8")
                  for path in (STACK.parent / "aws-base" / "role-password.sql", STACK / "database-bootstrap.sql"))
    docker("exec", "-i", *env_args(bootstrap), n["postgres"], "psql", "--no-psqlrc", "--quiet", "--file", "-",
           stdin=sql, env=with_env(bootstrap), quiet=True)
    print("lakekeeper-canary: the databases are made (database-bootstrap.sql)", flush=True)

    docker("run", NO_PULL, "--rm", *network, *root, *env_args(authz_datastore(s)), images["authz"], "migrate",
           env=with_env(authz_datastore(s)), quiet=True)
    # At prod's size: a canary on the whole runner passes what prod's task refuses.
    size = ["--cpus", str(prod_authz()["cpu"] / 1024), "--memory", f"{prod_authz()['memory']}m"]
    docker("run", NO_PULL, "-d", "--name", n["authz"], *network, *root, "--network-alias", "authz", *size, *env_args(authz_settings(c, s)),
           images["authz"], "run", env=with_env(authz_settings(c, s)), quiet=True)

    issuer = {"JSON_CONFIG": json.dumps(issuer_config(c)), "SERVER_PORT": str(ISSUER_PORT)}
    docker("run", NO_PULL, "-d", "--name", n["issuer"], *network, "--network-alias", "issuer", "-p", f"127.0.0.1::{ISSUER_PORT}",
           *env_args(issuer), images["issuer"], env=with_env(issuer))
    issuer_host = published(n["issuer"], ISSUER_PORT)
    wait_until("issuer", lambda: http_ok(f"http://{issuer_host}/{c['identity']['issuer_id']}/.well-known/openid-configuration"))

    settings = catalog_settings(c, s)
    docker("run", NO_PULL, "--rm", *network, *root, *env_args(settings), images["catalog"], "migrate", env=with_env(settings), quiet=True)
    port = c["catalog"]["port"]
    docker("run", NO_PULL, "-d", "--name", n["catalog"], *network, *root, *trust, "--network-alias", "catalog", "-p", f"127.0.0.1::{port}",
           *env_args(settings), images["catalog"], "serve", env=with_env(settings), quiet=True)
    catalog_host = published(n["catalog"], port)
    wait_until("catalog", lambda: http_ok(f"http://{catalog_host}/health"))

    operator = c["identity"]["operator"]
    reconcile = {
        "LAKEHOUSE_RECONCILE_CATALOG_URL": catalog_url(c),
        "LAKEHOUSE_RECONCILE_TOKEN_URI": f"{issuer_url(c)}/token",
        "LAKEHOUSE_RECONCILE_SCOPE": c["identity"]["scope"],
        # Gzipped and base64, as the apply hands it (infra/aws-lakekeeper reconciler.tf base64gzip).
        "LAKEHOUSE_RECONCILE_DECLARATION": base64.b64encode(gzip.compress(json.dumps(declared_lake).encode())).decode(),
        "LAKEHOUSE_RECONCILE_CLIENT_ID": client_id(operator),
        "LAKEHOUSE_RECONCILE_CLIENT_SECRET": s["clients"][operator],
        "LAKEHOUSE_RECONCILE_R2_CREDENTIAL": r2_credential,
    }
    docker("run", NO_PULL, "--rm", *network, *trust, "--entrypoint", PUBLISHER, *env_args(reconcile), image,
           "reconcile-lakehouse-catalog", env=with_env(reconcile), quiet=True)
    print("lakekeeper-canary: the reconciler made the warehouse and the operator", flush=True)


# --- a step ----------------------------------------------------------------------------------------------


def step(principal: str, arguments: list[str]) -> int:
    c = contract()
    state = load_state()
    n, s, run = state["names"], state["secrets"], state["run"]
    network = ["--network", n["network"]]
    if principal == "logscan":
        return logscan(state)
    if principal == "rust":
        operator = c["identity"]["operator"]
        values = {
            "LAKEHOUSE_CHECK_CATALOG_URI": f"{catalog_url(c)}/catalog",
            "LAKEHOUSE_CHECK_WAREHOUSE": c["warehouse"]["bucket"],
            "LAKEHOUSE_CHECK_TOKEN_URI": f"{issuer_url(c)}/token",
            "LAKEHOUSE_CHECK_SCOPE": c["identity"]["scope"],
            "LAKEHOUSE_CHECK_TABLE": "silver.w109_rust_smoke",  # names-are-declared-once: the rust probe's own smoke table in the canary's run-scoped warehouse, not a lakehouse table
            "LAKEHOUSE_CHECK_CLIENT_ID": client_id(operator),
            "LAKEHOUSE_CHECK_CLIENT_SECRET": s["clients"][operator],
        }
        command = ["docker", "run", NO_PULL, "--rm", *network, "--entrypoint", PUBLISHER, *env_args(values), state["image"], *arguments]
    else:
        if principal not in c["identity"]["principals"]:
            raise fail(f"no principal {principal} in the canary contract")
        values = probe_environment(c, s, run, principal)
        command = ["docker", "run", NO_PULL, "--rm", *network, "-v", f"{STACK / 'probes'}:/probes:ro", "--tmpfs", "/work:exec",
                   "-w", "/probes", *env_args(values), c["images"]["probe"], "python", "/probes/probe.py", *arguments]
    return subprocess.run(command, env=with_env(values), check=False).returncode


def logscan(state: dict) -> int:
    """T22: the run's container logs hold no credential (probes/log-scan.sh over the logs instead of CloudWatch)."""
    lines = work() / "container.log"
    with lines.open("w", encoding="utf-8") as out:
        for role in ROLES:
            result = subprocess.run(["docker", "logs", state["names"][role]], capture_output=True, text=True,
                                    encoding="utf-8", errors="replace", check=False)
            # The raw logs, on purpose: log-scan.sh searches them for the stack's credential values, and a redacted copy
            # would hide the very leak T22 looks for. The file is the run's private work file; only the scan reads it.
            out.write(result.stdout)  # nosemgrep: subprocess-output-is-redacted
            out.write(result.stderr)  # nosemgrep: subprocess-output-is-redacted
    values = {**secret_values(state["secrets"]), "LINES_FILE": str(lines)}
    return subprocess.run(["bash", str(STACK / "probes" / "log-scan.sh")], env=with_env(values), check=False).returncode


# --- down ------------------------------------------------------------------------------------------------


def down() -> int:
    c = contract()
    state = load_state()
    n = state["names"]
    for role in ROLES:
        subprocess.run(["docker", "rm", "--force", "--volumes", n[role]], capture_output=True, check=False)
    subprocess.run(["docker", "network", "rm", n["network"]], capture_output=True, check=False)
    account, key, secret = r2_parts()
    prefix = canary_root(c)
    # Every canary run's prefix: one canary runs at a time (aws-apply's job concurrency), so this is the run's own and
    # any an earlier run could not remove. With a short key to that prefix alone, signed as the vendor signs a lane's:
    # R2's answer here is the proof of the signing code on every canary.
    held = r2_credentials.sign(account, key, secret, c["warehouse"]["bucket"], "object-read-write", [f"{prefix}/"], 900)
    mask([held["secret_access_key"], held["session_token"]])
    removed = subprocess.run(
        ["aws", "s3", "rm", f"s3://{c['warehouse']['bucket']}/{prefix}/", "--recursive", "--only-show-errors",
         "--endpoint-url", f"https://{account}.r2.cloudflarestorage.com", "--region", "auto"],
        env=r2_environment(held), check=False)
    (work() / "state.json").unlink(missing_ok=True)
    print(f"lakekeeper-canary: removed the run's containers; s3://{c['warehouse']['bucket']}/{prefix}/ "
          f"{'removed' if removed.returncode == 0 else f'NOT removed (exit {removed.returncode})'}", flush=True)
    return removed.returncode


def canary_root(c: dict) -> str:
    """The prefix every run's warehouse is under (the contract's key_prefix before its <run>)."""
    root = c["warehouse"]["key_prefix"].split("/<run>", 1)[0].strip("/")
    if not root or "<run>" in root:
        raise fail(f"the canary's key_prefix {c['warehouse']['key_prefix']} has no prefix of its own before <run>")
    return root


def r2_environment(held: dict) -> dict:
    """The AWS CLI's environment for R2: the R2 keys and no AWS profile or role. An empty AWS_PROFILE is a profile
    named "" to the CLI (2026-12-02 run 46815912407: "The config profile () could not be found", the prefix stayed)."""
    env = {name: value for name, value in os.environ.items()
           if name not in ("AWS_PROFILE", "AWS_DEFAULT_PROFILE")}
    return {**env, "AWS_ACCESS_KEY_ID": held["access_key_id"], "AWS_SECRET_ACCESS_KEY": held["secret_access_key"],
            "AWS_SESSION_TOKEN": held["session_token"]}


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n", 1)[0])
    sub = parser.add_subparsers(dest="command", required=True)
    start = sub.add_parser("up")
    start.add_argument("--commit", required=True)
    start.add_argument("--run", required=True, help="the run's id: the GitHub run id and attempt")
    one = sub.add_parser("step")
    one.add_argument("principal")
    one.add_argument("arguments", nargs=argparse.REMAINDER)
    sub.add_parser("down")
    arguments = parser.parse_args(argv)
    if arguments.command == "up":
        return up(arguments.commit, arguments.run)
    if arguments.command == "step":
        return step(arguments.principal, arguments.arguments)
    return down()


if __name__ == "__main__":
    sys.exit(main())
