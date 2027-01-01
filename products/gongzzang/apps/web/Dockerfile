# The Gongzzang web as the platform account runs it: Next's standalone server. The release builds it
# with the other AWS images (docker-bake.json), after scripts/ci/generate-declared.sh wrote the
# web's generated files (lib/platform-hosts.json, lib/deals/deal-filters.json, lib/listings/listing-filters.json,
# lib/listings/listing-report.json, lib/listings/listing-words.json). One image serves every
# environment: what differs between them is read at run time (lib/env.ts), never inlined at build. The context is the
# repository root, where the webs' one lock is; Dockerfile.dockerignore keeps the rest of the repository out.
FROM node:24.24.0-bookworm@sha256:94e2ee3f505eff24c7ce2b866a6df9285f9652c42c9beefd1070ec3effc13e1f AS builder
WORKDIR /repo
# pnpm's version is package.json `packageManager`; corepack reads it. Only the web and the packages it uses install.
COPY package.json pnpm-lock.yaml pnpm-workspace.yaml /repo/
COPY products/gongzzang/apps/web/package.json /repo/products/gongzzang/apps/web/
COPY packages/korean/package.json /repo/packages/korean/
COPY packages/platform/package.json /repo/packages/platform/
COPY packages/ui/package.json /repo/packages/ui/
COPY packages/web-session/package.json /repo/packages/web-session/
RUN corepack enable && pnpm install --frozen-lockfile --filter "@gongzzang/web..."
COPY products/gongzzang/tsconfig.base.json /repo/products/gongzzang/
# What packages/platform and the web's schemas are generated from, which the build does first.
COPY platforms/foundation-platform/generated/openapi /repo/platforms/foundation-platform/generated/openapi
COPY platforms/foundation-platform/contracts/schema-registry /repo/platforms/foundation-platform/contracts/schema-registry
COPY platforms/foundation-platform/config/r2-connections.contract.json /repo/platforms/foundation-platform/config/
COPY packages /repo/packages
COPY products/gongzzang/apps/web /repo/products/gongzzang/apps/web
# lib/env.ts validates at import, which `next build` does: placeholders of the production shape, none of them inlined
# (no NEXT_PUBLIC_ value is set here) and none read at run time, where the task's own settings replace them.
RUN NEXT_TELEMETRY_DISABLED=1 \
    NAVER_MAPS_CLIENT_ID=build \
    ZITADEL_ISSUER=https://auth.gongzzang.invalid \
    ZITADEL_CLIENT_ID=image-build-client \
    ZITADEL_CLIENT_SECRET=image-build-client-secret \
    ZITADEL_AUDIENCE=image-build-audience \
    ZITADEL_ORGANIZATION_ID=image-build-organization \
    ZITADEL_REDIRECT_URI=https://gongzzang.invalid/api/auth/callback \
    DATABASE_URL=postgres://gongzzang@db.gongzzang.invalid:5432/gongzzang?sslmode=require \
    DB_POOL_MAX=2 \
    FOUNDATION_PLATFORM_MEMBER_SIGN_IN_CALLER=image-build-sign-in-caller \
    pnpm -C products/gongzzang/apps/web build

FROM node:24.24.0-bookworm-slim@sha256:57701ab7c5e907b8a28c043c4ae5dad66156fc2016bc05602f07d688cf2c0202 AS runtime
WORKDIR /app
# The tunnel in front (cloudflared) keeps a quiet connection for 90 seconds, the end-to-end run's front door for 120. Node
# closes one after 6 by itself, and a write sent as it closes is answered 502: whoever is in front closes first.
ENV NODE_ENV=production NEXT_TELEMETRY_DISABLED=1 PORT=3000 HOSTNAME=0.0.0.0 KEEP_ALIVE_TIMEOUT=125000
COPY --from=builder /repo/products/gongzzang/apps/web/.next/standalone /app
COPY --from=builder /repo/products/gongzzang/apps/web/.next/static /app/products/gongzzang/apps/web/.next/static
# One executable, which the release's start check runs with no settings (scripts/deploy/image_checks.py).
RUN printf '#!/bin/sh\nexec node /app/products/gongzzang/apps/web/server.js "$@"\n' >/usr/local/bin/gongzzang-web \
    && chmod 0755 /usr/local/bin/gongzzang-web
USER 10001:10001
EXPOSE 3000
ENTRYPOINT ["/usr/local/bin/gongzzang-web"]
