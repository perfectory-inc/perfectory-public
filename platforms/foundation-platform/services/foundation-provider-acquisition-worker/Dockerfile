# The task that brings the files V-World gives only through the RAON K agent (config/aws-platform.contract.json
# collect.lanes.vworld_dataset_sweep.files.task, infra/aws/task-lanes.tf): the vendor's agent with its display, the browser that
# walks the provider's page and raon_batch.py. Both containers of the task start from it. linux/amd64 alone, for the agent ships
# for nothing else: built on GitHub's x86 runner (scripts/deploy/images.py ON_X86), never emulated.
#
# The agent package's URL (the vendor's; V-World publishes only the Windows agent) and sha256 come from the one place they are
# pinned, config/provider-agent-packages.contract.json. The arguments have no defaults on purpose.
FROM python:3.11-bookworm@sha256:59ce5371bb6eb927616f5882ac7a38a9230df547ef128c25f2e52327c2639fc6

SHELL ["/bin/bash", "-o", "pipefail", "-c"]

ARG RAON_DEB_URL
ARG RAON_DEB_SHA256
# The browser patchright downloads, whole. A new scrapling brings a new patchright and so a new browser: the build
# fails here and prints the new sum.
ARG PATCHRIGHT_BROWSER_BUNDLE_SHA256=65012a433ce5efb77d26fdc13c861ebaf19cef45d33aeda03e214ef156d79eba

ENV PYTHONUNBUFFERED=1 \
    PYTHONPATH=/app/src \
    PLAYWRIGHT_BROWSERS_PATH=/ms-playwright

RUN test -n "${RAON_DEB_URL}" \
    && test -n "${RAON_DEB_SHA256}"

# Debian's packages carry no version: a new base image digest (Renovate raises one for each Debian fix) builds this
# layer again from Debian's current archive. A pinned version is raised by nothing, and one older than the base's own
# stops the build (2026-11-25).
RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        cron \
        dbus-x11 \
        xvfb \
        libasound2 \
        libatk-bridge2.0-0 \
        libatk1.0-0 \
        libcairo2 \
        libcups2 \
        libdbus-1-3 \
        libdrm2 \
        libgbm1 \
        libgtk-3-0 \
        libnspr4 \
        libnss3 \
        libpango-1.0-0 \
        libx11-xcb1 \
        libxcomposite1 \
        libxdamage1 \
        libxfixes3 \
        libxkbcommon0 \
        libxrandr2 \
        libxss1 \
        fonts-liberation \
    && rm -rf /var/lib/apt/lists/*

RUN curl -fsSL "${RAON_DEB_URL}" -o /tmp/raonk-2018_amd64.deb \
    && echo "${RAON_DEB_SHA256}  /tmp/raonk-2018_amd64.deb" | sha256sum -c - \
    && apt-get update \
    && apt-get install -y --no-install-recommends /tmp/raonk-2018_amd64.deb \
    && rm -f /tmp/raonk-2018_amd64.deb \
    && rm -rf /var/lib/apt/lists/* \
    && (crontab -l 2>/dev/null | grep -v '/opt/raonk-2018/scripts/service.sh' | crontab - || true)

WORKDIR /app
COPY services/foundation-provider-acquisition-worker/requirements.txt ./
RUN python -m pip install --no-cache-dir --require-hashes -r requirements.txt \
    && python -m patchright install chromium \
    && bundle="$(find /ms-playwright -type f -print0 | sort -z | xargs -0 sha256sum | sha256sum | cut -d' ' -f1)" \
    && echo "browser bundle ${bundle}" \
    && test "${bundle}" = "${PATCHRIGHT_BROWSER_BUNDLE_SHA256}"

# The agent runs as its own user in a container of its own (the contract's files.task.agent): its entry point, root's and not its
# user's to change, and the one directory it shares with the task's container, where it says when it listens. Fargate copies a
# VOLUME's directory, its owner too, into the task volume mounted at the same path (Amazon ECS developer guide, bind mounts), so
# the agent's user can write it there.
COPY --chmod=0755 services/foundation-provider-acquisition-worker/scripts/raon-agent-entrypoint.sh /usr/local/bin/raon-agent-entrypoint.sh
RUN useradd --create-home app \
    && useradd --system --no-create-home --home-dir /tmp --shell /usr/sbin/nologin raonk \
    && install --directory --owner=raonk --group=raonk --mode=0755 /run/raon-agent
VOLUME ["/run/raon-agent"]

COPY services/foundation-provider-acquisition-worker/src ./src

USER app
# The run says what to bring and where to (task_lane.bring_params).
ENTRYPOINT ["python", "-m", "foundation_provider_acquisition.raon_batch"]
