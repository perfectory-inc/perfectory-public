# RDS's PostgreSQL 17 with PostGIS and TLS, on this runner's architecture (postgis/postgis has no arm64 image).
FROM postgres:17-bookworm@sha256:b05ed042e6779f57c6a9b67eb475035c254a7ac8b6dfb1280491aa5bd83da3b8
RUN apt-get update && apt-get install -y --no-install-recommends postgresql-17-postgis-3 ssl-cert \
  && usermod -aG ssl-cert postgres && rm -rf /var/lib/apt/lists/*
