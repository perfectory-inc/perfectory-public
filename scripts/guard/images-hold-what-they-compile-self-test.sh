#!/usr/bin/env bash
# Proves the guard finds a file an image compiles and does not hold: in fixtures, since every real image holds its own.
set -euo pipefail
# This test builds real Git repositories. Under a pre-push hook the inherited
# GIT_DIR made every `git -C "$dir"` below address the real checkout instead,
# and the fixture commits landed on the branch being pushed. `fixture_git`
# pins the binding to $dir and refuses any target outside the directory
# `fixture_root` created, so that outcome is no longer expressible here.
. "$(dirname "$0")/lib/fixture-repo.sh"

root="$(cd "$(dirname "$0")/../.." && pwd -P)"
checker="$root/scripts/guard/images-hold-what-they-compile.py"
if [ ! -f "$checker" ]; then
  echo "FAIL images-hold-what-they-compile-self-test: missing $checker" >&2
  exit 1
fi

fixture_root
test_root="$FIXTURE_ROOT"
cleanup() {
  if [ -n "${test_root:-}" ] && [ -d "$test_root" ]; then
    rm -rf -- "$test_root"
  fi
}
trap cleanup EXIT

expect_accepted() {
  local label="$1" dir="$2"
  if ! python3 "$checker" "$dir" >/dev/null 2>&1; then
    echo "FAIL images-hold-what-they-compile-self-test: $label should have been accepted" >&2
    exit 1
  fi
}

expect_rejected() {
  local label="$1" dir="$2"
  local output
  if output="$(python3 "$checker" "$dir" 2>&1)"; then
    echo "FAIL images-hold-what-they-compile-self-test: $label should have been rejected" >&2
    exit 1
  fi
  # A crash is not a rejection: it would pass here and fail every real run.
  case "$output" in
    *Traceback*)
      printf 'FAIL images-hold-what-they-compile-self-test: %s crashed the checker:\n%s\n' "$label" "$output" >&2
      exit 1
      ;;
  esac
}

# Every read an image compiles must be in that image (images-hold-what-they-compile.py). 2026-10-29 the
# publisher image lacked contracts/: each release build on main failed for 11 hours, and the pull
# requests, compiled from the checkout, all passed. A workspace whose `app` is built by a Dockerfile
# that compose names; `lib` compiles in contracts/c.json, a test module and a feature-gated module
# read files the image never gets.
make_image_fixture() {
  local dir="$1" copy_contracts="$2" ignore="$3" lib_features="$4"
  mkdir -p "$dir/ws/app/src" "$dir/ws/lib/src" "$dir/ws/contracts" "$dir/ws/outside"
  fixture_git "$dir" init -q
  fixture_git "$dir" config user.email guard@example.invalid
  fixture_git "$dir" config user.name guard
  printf '[workspace]\nmembers = ["app", "lib"]\n' >"$dir/ws/Cargo.toml"
  printf '[package]\nname = "app"\n\n[dependencies]\nlib = { path = "../lib"%s }\n\n[dev-dependencies]\nlib = { path = "../lib", features = ["fixtures"] }\n' \
    "$lib_features" >"$dir/ws/app/Cargo.toml"
  printf 'fn main() {}\n' >"$dir/ws/app/src/main.rs"
  printf '[package]\nname = "lib"\n\n[features]\nfixtures = []\n' >"$dir/ws/lib/Cargo.toml"
  {
    printf '// A comment naming include_str!("../../outside/x.json") reads nothing.\n'
    printf 'pub const C: &str = include_str!(\n    "../../contracts/c.json"\n);\n'
    printf '#[cfg(feature = "fixtures")]\npub mod fixtures;\n'
    printf '#[cfg(test)]\nmod tests;\n'
    printf '#[cfg(test)]\nmod inline {\n    const X: &str = include_str!("../../outside/x.json");\n}\n'
  } >"$dir/ws/lib/src/lib.rs"
  printf 'const Y: &str = include_str!("../../outside/y.json");\n' >"$dir/ws/lib/src/fixtures.rs"
  printf 'const X: &str = include_str!("../../outside/x.json");\n' >"$dir/ws/lib/src/tests.rs"
  printf '{}\n' >"$dir/ws/contracts/c.json"
  printf '{}\n' >"$dir/ws/outside/x.json"
  printf '{}\n' >"$dir/ws/outside/y.json"
  {
    printf 'FROM rust:1 AS chef\nWORKDIR /w\n'
    printf 'FROM chef AS build\nCOPY Cargo.toml /w/\nCOPY app /w/app\nCOPY lib /w/lib\n'
    [ "$copy_contracts" = yes ] && printf 'COPY contracts /w/contracts\n'
    printf 'RUN cargo build --locked --release \\\n    -p app\n'
  } >"$dir/ws/Dockerfile"
  printf 'services:\n  app:\n    build:\n      context: .\n      dockerfile: Dockerfile\n' >"$dir/ws/compose.yml"
  [ -z "$ignore" ] || printf '%s\n' "$ignore" >"$dir/ws/.dockerignore"
  fixture_git "$dir" add -A
  fixture_git "$dir" -c commit.gpgsign=false commit -q -m fixture
}

image_holds="$test_root/image-holds"
make_image_fixture "$image_holds" yes "" ""
expect_accepted "an image that holds what it compiles in; test and unused-feature reads left out" "$image_holds"

image_lacks="$test_root/image-lacks"
make_image_fixture "$image_lacks" no "" ""
expect_rejected "an image whose build stage never copies a file it compiles in (2026-10-29)" "$image_lacks"

image_ignores="$test_root/image-ignores"
make_image_fixture "$image_ignores" yes "**/contracts" ""
expect_rejected "a compiled-in file the .dockerignore keeps out of the context" "$image_ignores"

image_feature="$test_root/image-feature"
make_image_fixture "$image_feature" yes "" ', features = ["fixtures"]'
expect_rejected "a feature a normal dependency switches on compiles a read the image lacks" "$image_feature"

# A context above the workspace (the Gongzzang API's: the repository root, so a platform contract is in it): the run
# names the workspace by --manifest-path, files keep their repository paths, and an inline module's file child
# (`mod http { pub mod x; }`, src/http/x.rs) is walked.
make_rooted_fixture() {
  local dir="$1" copy_contracts="$2"
  make_image_fixture "$dir" yes "" ""
  mkdir -p "$dir/ws/app/src/http"
  printf 'mod http {\n    pub mod x;\n}\nfn main() {}\n' >"$dir/ws/app/src/main.rs"
  printf 'pub const X: &str = include_str!("../../../contracts/c.json");\n' >"$dir/ws/app/src/http/x.rs"
  {
    printf 'FROM rust:1 AS build\nWORKDIR /r\nCOPY ws/Cargo.toml ws/\nCOPY ws/app ws/app\nCOPY ws/lib ws/lib\n'
    [ "$copy_contracts" = yes ] && printf 'COPY ws/contracts ws/contracts\n'
    printf 'RUN cargo build --locked --release --manifest-path ws/Cargo.toml -p app\n'
  } >"$dir/ws/Dockerfile.rooted"
  printf 'services:\n  app:\n    build:\n      context: .\n      dockerfile: ws/Dockerfile.rooted\n' >"$dir/compose.yml"
  fixture_git "$dir" add -A
  fixture_git "$dir" -c commit.gpgsign=false commit -q -m rooted
}

rooted_holds="$test_root/rooted-holds"
make_rooted_fixture "$rooted_holds" yes
expect_accepted "a context above the workspace that holds what an inline module's child compiles in" "$rooted_holds"

rooted_lacks="$test_root/rooted-lacks"
make_rooted_fixture "$rooted_lacks" no
expect_rejected "a context above the workspace whose image lacks what an inline module's child compiles in" "$rooted_lacks"

echo "OK images-hold-what-they-compile-self-test"
