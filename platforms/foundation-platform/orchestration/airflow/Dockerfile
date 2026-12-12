# The release's Airflow (compose.orchestration.yml, every Airflow service): the pinned apache/airflow with
# dagster-airlift's in-airflow part, so a job at `dagster_stage: proxied` can hand its `run` task to Dagster
# (orchestration/dags/foundation_jobs.py, root ADR-0431 §5). Apache Airflow's own advice for production
# is this: extend the reference image, never install at container start (_PIP_ADDITIONAL_REQUIREMENTS).
# The DAGs, the job list and the code are the release's, mounted read-only as before; the image adds one
# wheel and nothing else.
FROM apache/airflow:3.4.1@sha256:027275fd9c9e4a646b4a91e1b2a0cf4cf3bf04b3c6a7f22e7894f1d04ede55f7

ENV PIP_DISABLE_PIP_VERSION_CHECK=1

# The wheel, checked against the lock's hash, without dependencies: what it needs is Airflow's and keeps
# Airflow's pins, which `pip check` then holds to the wheel's requirements. The import is the proxy's.
# Owned by the image's user (airflow), who installs into its own site and removes the lock after.
COPY --chown=airflow:0 orchestration/airflow/requirements.txt /tmp/airlift-requirements.txt
RUN pip install --no-cache-dir --require-hashes --only-binary=:all: --no-deps -r /tmp/airlift-requirements.txt \
    && pip check \
    && python -c "from dagster_airlift.in_airflow import BaseProxyTaskToDagsterOperator" \
    && rm /tmp/airlift-requirements.txt
