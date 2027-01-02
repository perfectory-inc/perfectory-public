"""What the image's own check (scripts/deploy/image_checks.py `raon`, which starts it) cannot see."""

from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[3]
DOCKERIGNORE = REPO_ROOT / ".dockerignore"
DOCKERFILE = REPO_ROOT / "apps" / "foundation-provider-acquisition-worker" / "Dockerfile"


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


def test_what_is_downloaded_is_checked_before_it_is_installed() -> None:
    # The package's address and sha256 are build arguments without defaults: the one place they are pinned is
    # config/provider-agent-packages.contract.json, which the build script reads.
    dockerfile = DOCKERFILE.read_text(encoding="utf-8")
    assert "\nARG RAON_DEB_URL\n" in dockerfile and "\nARG RAON_DEB_SHA256\n" in dockerfile
    fetch = dockerfile.index('curl -fsSL "${RAON_DEB_URL}" -o /tmp/raonk-2018_amd64.deb')
    check = dockerfile.index('echo "${RAON_DEB_SHA256}  /tmp/raonk-2018_amd64.deb" | sha256sum -c -')
    install = dockerfile.index("apt-get install -y --no-install-recommends /tmp/raonk-2018_amd64.deb")
    assert fetch < check < install
    assert "raonk.com" not in dockerfile and "vworld.kr" not in dockerfile, "no address is spelled here"
    assert "pip install --no-cache-dir --require-hashes" in dockerfile
