# The Gongzzang web as the platform account runs it: Next's standalone server. CI builds it into the signed release
# with the other AWS images (scripts/deploy/aws-images-build.py), after scripts/ci/generate-declared.sh wrote the
# web's generated files (lib/platform-hosts.json, lib/listings/listing-filters.json, lib/listings/listing-report.json). One image serves every
# environment: what differs between them is read at run time (lib/env.ts), never inlined at build.
FROM node:24.22.3-bookworm@sha256:49f7adaf9f1574bc45c20ea317139b39a59d7e758d0e93745e112fd85cb42623 AS builder
WORKDIR /app
# pnpm's version is package.json `packageManager`; corepack reads it. Only the web and the packages it uses install.
COPY package.json pnpm-lock.yaml pnpm-workspace.yaml /app/
COPY apps/web/package.json /app/apps/web/
COPY packages/ui/package.json /app/packages/ui/
RUN corepack enable && pnpm install --frozen-lockfile --filter "@gongzzang/web..."
COPY tsconfig.base.json /app/
COPY packages /app/packages
COPY apps/web /app/apps/web
# lib/env.ts validates at import, which `next build` does: placeholders of the production shape, none of them inlined
# (no NEXT_PUBLIC_ value is set here) and none read at run time, where the task's own settings replace them.
# The deployment id is the build's own: a page of the build before reloads on its next navigation instead of asking this
# one for files it does not have (Next's deploymentId).
RUN NEXT_DEPLOYMENT_ID="$(cat /proc/sys/kernel/random/uuid)" \
    NEXT_TELEMETRY_DISABLED=1 \
    GONGZZANG_API_URL=http://127.0.0.1:8080 \
    NAVER_MAPS_CLIENT_ID=build \
    ZITADEL_ISSUER=https://auth.gongzzang.invalid \
    ZITADEL_CLIENT_ID=image-build-client \
    ZITADEL_AUDIENCE=image-build-audience \
    ZITADEL_ORGANIZATION_ID=image-build-organization \
    ZITADEL_REDIRECT_URI=https://gongzzang.invalid/api/auth/callback \
    DATABASE_URL=postgres://gongzzang@db.gongzzang.invalid:5432/gongzzang?sslmode=require \
    DB_POOL_MAX=2 \
    SESSION_SECRET=image-build-session-secret-32-bytes-ok \
    INTERNAL_AUTH_SECRET=image-build-internal-auth-secret-32-ok \
    pnpm --filter @gongzzang/web build

FROM node:24.22.3-bookworm-slim@sha256:873f586f3794f52281bd039bf02c048a0be08fde619338f9941bad1eb6b34530 AS runtime
WORKDIR /app
ENV NODE_ENV=production NEXT_TELEMETRY_DISABLED=1 PORT=3000 HOSTNAME=0.0.0.0
COPY --from=builder /app/apps/web/.next/standalone /app
COPY --from=builder /app/apps/web/.next/static /app/apps/web/.next/static
COPY --from=builder /app/apps/web/public /app/apps/web/public
# One executable, which the release's start check runs with no settings (scripts/deploy/aws-images-build.py).
RUN printf '#!/bin/sh\nexec node /app/apps/web/server.js "$@"\n' >/usr/local/bin/gongzzang-web \
    && chmod 0755 /usr/local/bin/gongzzang-web
USER 10001:10001
EXPOSE 3000
ENTRYPOINT ["/usr/local/bin/gongzzang-web"]
