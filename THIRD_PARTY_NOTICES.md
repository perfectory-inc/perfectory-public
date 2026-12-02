# Third-party notices

First-party material is governed by
[`LICENSES/LicenseRef-Proprietary.txt`](LICENSES/LicenseRef-Proprietary.txt).
The following bundled third-party material is excluded from that license.

## Pretendard 1.3.9

- Covered files: `products/gongzzang/apps/web/public/fonts/**/*.woff2` and
  `pretendardvariable-dynamic-subset.css`
- Copyright: Copyright (c) 2021, Kil Hyung-jin
- Reserved Font Name: Pretendard
- License: SIL Open Font License 1.1
- Upstream: https://github.com/orioncactus/pretendard/tree/v1.3.9
- Bundled license:
  `products/gongzzang/apps/web/public/fonts/LICENSE-PRETENDARD.txt`

## aws-smithy-runtime 1.16.2: the client rate limiter

- Covered file:
  `platforms/foundation-platform/crates/technical/outbound-http-infrastructure/src/provider_rate/client_rate_limiter.rs`
- Copyright: Copyright Amazon.com, Inc. or its affiliates. All Rights Reserved.
- License: Apache License 2.0
- Upstream: https://github.com/smithy-lang/smithy-rs/blob/main/rust-runtime/aws-smithy-runtime/src/client/retries/client_rate_limiter.rs
  (crate aws-smithy-runtime 1.16.2)
- Modified: the file's header lists the changes from upstream (root ADR-0629).
- License text: `LICENSES/Apache-2.0.txt`

Apart from the file above, Cargo and npm dependencies are not copied into this source tree. Their
licenses remain governed by their upstream packages and lockfiles. Release
artifacts must generate and retain a dependency SBOM and attribution report.
