# The Gongzzang web as the platform account runs it: Next's standalone server. CI builds it into the signed release
# with the other AWS images (scripts/deploy/aws-images-build.py), after scripts/ci/generate-declared.sh wrote the
# web's generated files (lib/platform-hosts.json, lib/listings/listing-filters.json). One image serves every
# environment: what differs between them is read at run time (lib/env.ts), never inlined at build.
FROM node:24.20.0-bookworm@sha256:be23f54a88d34e8824c741b19b91064094f92c1c97b194144bfc8b50d67258e2 AS builder
WORKDIR /app
# pnpm's version is package.json `packageManager`; corepack reads it. Only the web and the packages it uses install.
COPY package.json pnpm-lock.yaml pnpm-workspace.yaml /app/
COPY apps/web/package.json /app/apps/web/
COPY packages/ui/package.json /app/packages/ui/
COPY packages/api-types/package.json /app/packages/api-types/
RUN corepack enable && pnpm install --frozen-lockfile --filter "@gongzzang/web..."
COPY tsconfig.base.json /app/
# packages/api-types imports the API contract straight from the service.
COPY services/gongzzang-api/openapi.json /app/services/gongzzang-api/openapi.json
COPY packages /app/packages
COPY apps/web /app/apps/web
# lib/env.ts validates at import, which `next build` does: placeholders of the production shape, none of them inlined
# (no NEXT_PUBLIC_ value is set here) and none read at run time, where the task's own settings replace them.
RUN NEXT_TELEMETRY_DISABLED=1 \
    GONGZZANG_API_URL=http://127.0.0.1:8080 \
    NAVER_MAPS_CLIENT_ID=build \
    ZITADEL_ISSUER=https://auth.gongzzang.invalid \
    ZITADEL_CLIENT_ID=image-build-client \
    ZITADEL_AUDIENCE=image-build-audience \
    ZITADEL_ORGANIZATION_ID=image-build-organization \
    ZITADEL_REDIRECT_URI=https://gongzzang.invalid/api/auth/callback \
    DATABASE_URL=postgres://gongzzang@db.gongzzang.invalid:5432/gongzzang?sslmode=require \
    SESSION_SECRET=image-build-session-secret-32-bytes-ok \
    INTERNAL_AUTH_SECRET=image-build-internal-auth-secret-32-ok \
    pnpm --filter @gongzzang/web build

FROM node:24.20.0-bookworm@sha256:be23f54a88d34e8824c741b19b91064094f92c1c97b194144bfc8b50d67258e2 AS runtime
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
