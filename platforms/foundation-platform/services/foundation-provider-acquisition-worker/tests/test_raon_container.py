from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[3]
DOCKERIGNORE = REPO_ROOT / ".dockerignore"
BATCH_DOCKERFILE = REPO_ROOT / "services/foundation-provider-acquisition-worker/Dockerfile.raon-batch"
BATCH_ENTRYPOINT = REPO_ROOT / "services/foundation-provider-acquisition-worker/scripts/raon-batch-entrypoint.sh"
AGENT_ENTRYPOINT = REPO_ROOT / "services/foundation-provider-acquisition-worker/scripts/raon-agent-entrypoint.sh"
PYPROJECT = REPO_ROOT / "services/foundation-provider-acquisition-worker/pyproject.toml"
NAMING_CONTRACT_COPY = (
    "COPY config/environment-variable-naming.contract.json "
    "/app/config/environment-variable-naming.contract.json"
)


def test_dockerignore_excludes_secret_and_heavy_paths_from_image_context() -> None:
    lines = {
        line.strip()
        for line in DOCKERIGNORE.read_text(encoding="utf-8").splitlines()
        if line.strip() and not line.strip().startswith("#")
    }

    assert ".env" in lines
    assert ".env.*" in lines
    assert "!.env.example" in lines
    assert "!.env.local.example" in lines
    assert ".git" in lines
    assert "target" in lines
    assert "**/__pycache__" in lines


def assert_installs_the_pinned_package(dockerfile: str) -> None:
    # The package URL and sha256 are build arguments without defaults; the one place
    # they are pinned is config/provider-agent-packages.contract.json, which the build script reads.
    # The downloaded bytes are checked before they are installed.
    assert "\nARG RAON_DEB_URL\n" in dockerfile
    assert "\nARG RAON_DEB_SHA256\n" in dockerfile
    assert 'RUN test -n "${RAON_DEB_URL}"' in dockerfile
    assert 'test -n "${RAON_DEB_SHA256}"' in dockerfile
    fetch = dockerfile.index('curl -fsSL "${RAON_DEB_URL}" -o /tmp/raonk-2018_amd64.deb')
    check = dockerfile.index('echo "${RAON_DEB_SHA256}  /tmp/raonk-2018_amd64.deb" | sha256sum -c -')
    install = dockerfile.index("apt-get install -y --no-install-recommends /tmp/raonk-2018_amd64.deb")
    assert fetch < check < install, "the bytes are checked before they are installed"
    assert "raonk.com" not in dockerfile and "vworld.kr" not in dockerfile, "no URL is spelled here"


def test_raon_batch_container_runs_the_releases_importer_and_the_batch_entrypoint() -> None:
    dockerfile = BATCH_DOCKERFILE.read_text(encoding="utf-8")
    entrypoint = BATCH_ENTRYPOINT.read_text(encoding="utf-8")

    # No Rust is built into the image: the run mounts the admitted release's publisher.
    instructions = "\n".join(
        line for line in dockerfile.splitlines() if not line.lstrip().startswith("#")
    )
    assert "FROM rust:" not in instructions
    assert "cargo build" not in instructions
    assert "foundation-outbox-publisher" not in instructions
    assert_installs_the_pinned_package(dockerfile)
    assert "COPY . ." not in dockerfile and "COPY .env" not in dockerfile
    assert "USER app" in dockerfile

    assert "[[ ! -x /usr/local/bin/foundation-outbox-publisher ]]" in entrypoint
    assert entrypoint.index("foundation-outbox-publisher is not mounted") < entrypoint.index("Opened http port"), (
        "a missing importer stops the run before it waits for the agent"
    )
    assert "foundation_provider_acquisition.raon_batch" in entrypoint
    assert "PROVIDER_ACQUISITION_SELECTION_JSON" in entrypoint
    assert "PROVIDER_ACQUISITION_SELECTION_JSON_INLINE" in entrypoint
    assert "PROVIDER_ACQUISITION_SELECTION_JSON_BASE64" in entrypoint
    assert "BATCH_ID" in entrypoint
    # W123o: the vendor's agent runs in a container of its own (raon-agent-entrypoint.sh, started under env -i by the
    # task definition, orchestration/tests/test_task_lane.py TheAgentRunsApart); the batch only waits for its line.
    assert "/opt/raonk-2018/raonk-2018" not in entrypoint and "Xvfb " not in entrypoint
    agent = AGENT_ENTRYPOINT.read_text(encoding="utf-8")
    assert "/opt/raonk-2018/raonk-2018 --no-sandbox" in agent and "Xvfb " in agent
    for name in ("DATABASE_URL", "AWS_", "FOUNDATION_PLATFORM_", "R2_"):
        assert name not in agent, name
    assert "--rust-binary" in entrypoint
    assert "/usr/local/bin/foundation-outbox-publisher" in entrypoint
    assert "powershell" not in entrypoint.lower()
    assert ".ps1" not in entrypoint.lower()


def test_the_raon_image_carries_the_naming_contract_consumed_by_python_and_rust() -> None:
    batch_dockerfile = BATCH_DOCKERFILE.read_text(encoding="utf-8")

    assert NAMING_CONTRACT_COPY in batch_dockerfile


def test_provider_acquisition_worker_installs_scrapling_browser_fetcher_extra() -> None:
    pyproject = PYPROJECT.read_text(encoding="utf-8")

    assert '"scrapling[fetchers]"' in pyproject
    assert '"scrapling",' not in pyproject
