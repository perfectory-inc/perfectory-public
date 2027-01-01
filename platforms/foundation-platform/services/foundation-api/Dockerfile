# The staff server, and foundation-migrate, which brings the database to this commit's migrations before the servers start.
#   foundation-servers:local  the servers' programs of this commit (orchestration/deploy/Dockerfile.programs)
FROM debian:bookworm-slim@sha256:8fc23199a66929a35c183c2592c022cd5a99f07fd512fc0e1b9cee4b7329fe2c AS runtime
COPY --from=foundation-servers:local /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
COPY --from=foundation-servers:local /usr/local/bin/foundation-api /usr/local/bin/foundation-api
COPY --from=foundation-servers:local /usr/local/bin/foundation-migrate /usr/local/bin/foundation-migrate
# GET /catalog/v1/pipeline-graph reads the registry at run time. Its default path is resolved against
# the build tree, which the runtime image does not have, so the endpoint answered 500 in production
# until the registry was carried here and named by its environment variable (2026-09-30).
COPY docs/catalog/pipeline-graph.v1.json /usr/local/share/foundation-platform/pipeline-graph.v1.json
ENV FOUNDATION_PLATFORM_PIPELINE_GRAPH_REGISTRY_PATH=/usr/local/share/foundation-platform/pipeline-graph.v1.json
# GET /data-catalog/v1/lanes lists the AWS lanes of this job list, and a run-now names one of
# them, carried the same way and for the same reason.
COPY orchestration/jobs.v1.json /usr/local/share/foundation-platform/jobs.v1.json
ENV FOUNDATION_PLATFORM_SCHEDULED_JOBS_PATH=/usr/local/share/foundation-platform/jobs.v1.json
USER 10001:10001
EXPOSE 8080
HEALTHCHECK --interval=10s --timeout=5s --retries=5 \
    CMD ["/usr/local/bin/foundation-api", "--healthcheck"]
ENTRYPOINT ["/usr/local/bin/foundation-api"]
