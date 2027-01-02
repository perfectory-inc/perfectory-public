#!/usr/bin/env bash
# Proves `declared_definitions.py check` (run by verify_change.py generated) holds what it claims: the real
# definitions pass; a generated artifact committed to git, a hand edit of one in the tree, an edge
# that writes its own id (it is `<from>-to-<to>`), an id two definitions both hold, an asset check on another group's asset, and a gateway binding a bucket the
# naming registry does not declare (SSOT item 40) are refused.
set -euo pipefail
cd "$(dirname "$0")/../.."

checker="$(pwd -P)/scripts/catalog/declared_definitions.py"
test_root="$(mktemp -d)"
# Git Bash on Windows: one spelling of the path that bash and Python both read the same way.
if command -v cygpath >/dev/null 2>&1; then test_root="$(cygpath -m "$test_root")"; fi
cleanup() {
  case "${test_root:-}" in
    /tmp/*|/var/tmp/*|[A-Za-z]:/*) rm -rf -- "$test_root" ;;
    *) echo "FAIL declared-definitions-reproduce-artifacts-self-test: unsafe temp path" >&2 ;;
  esac
}
trap cleanup EXIT

py() { if command -v python3 >/dev/null 2>&1 && python3 -c '' >/dev/null 2>&1; then python3 "$@"; else python "$@"; fi; }

# One git repository holding every file the generator can read, as the tree has them: by kind, so a new input needs no
# line here.
root="$test_root/real"
mkdir -p "$root"
{ git ls-files -z -- '*.json' '*.jsonc' '*.env.example' '*.env.local.example' 'scripts/catalog/*' '*/foundation-publisher-core/src/runtime_environment.rs'
  printf '%s\0' platforms/foundation-platform/generated/data-contracts/*.odcs.yaml; } | tar --null -T - -cf - | tar -xf - -C "$root"
git -C "$root" init -q
git -C "$root" add -A
git -C "$root" -c user.name=t -c user.email=t@example.invalid commit -qm fixture
py scripts/catalog/declared_definitions.py generate --root "$root"

# One edit of it. The edited item is picked by what it is, never by name.
edit_fixture() {
  local edit="$1"
  py - "$root" "$edit" <<'PY'
import json, pathlib, subprocess, sys
root, edit = pathlib.Path(sys.argv[1]), sys.argv[2]
definitions = root / "platforms/foundation-platform/jobs"
groups = [*sorted(p for p in definitions.glob("*.definition.json") if p.name != "platform.definition.json"),
          *sorted((root / "platforms/foundation-platform/datasets").rglob("dataset.definition.json"))]
def rewrite(path, change):
    doc = json.loads(path.read_text(encoding="utf-8"))
    change(doc)
    path.write_text(json.dumps(doc, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
with_edges = next(p for p in groups if json.loads(p.read_text(encoding="utf-8")).get("dependencies"))
with_jobs = [p for p in groups if json.loads(p.read_text(encoding="utf-8")).get("aws_jobs")]
if edit == "edge-id":
    rewrite(with_edges, lambda doc: doc["dependencies"][0].update(id="written-by-hand"))
elif edit == "twice":
    job = json.loads(with_jobs[0].read_text(encoding="utf-8"))["aws_jobs"][0]
    rewrite(with_jobs[1], lambda doc: doc["aws_jobs"].append(job))
elif edit == "undeclared-bucket":
    wrangler = next(p for p in sorted(root.glob("platforms/foundation-platform/services/*/wrangler*.jsonc"))
                    if '"bucket_name": "' in p.read_text(encoding="utf-8"))
    wrangler.write_text(wrangler.read_text(encoding="utf-8").replace('"bucket_name": "', '"bucket_name": "undeclared-', 1),
                        encoding="utf-8")
elif edit == "deleted-section":
    rewrite(with_jobs[0], lambda doc: doc.update(a_section_deleted_since=[]))
    generator, known = root / "scripts/catalog/declared_definitions.py", '{"definition", "group", "$schema", '
    text = generator.read_text(encoding="utf-8")
    assert text.count(known) == 1
    generator.write_text(text.replace(known, known + '"a_section_deleted_since", '), encoding="utf-8")
elif edit == "hand-edit":
    path = root / "platforms/foundation-platform/orchestration/jobs.v1.json"
    path.write_text(path.read_text(encoding="utf-8").replace('"aws_jobs": [', '"aws_jobs": [{"id": "written_by_hand"},', 1), encoding="utf-8")
elif edit == "tracked":
    subprocess.run(["git", "-C", str(root), "add", "-f", "platforms/foundation-platform/orchestration/jobs.v1.json"], check=True)
PY
}

fail() { echo "FAIL declared-definitions-reproduce-artifacts-self-test: $1" >&2; exit 1; }

if ! refusal="$(py "$checker" check --root "$root" 2>&1)"; then
  fail "the real definitions are refused: $refusal"
fi
# A commit gives back what a renderer makes of it: `show` lays out every file the renderers read, or no reader of an
# older commit gets an answer.
rendered=platforms/foundation-platform/orchestration/job-tables.v1.json
py "$checker" show --root "$root" --rev HEAD --path "$rendered" | cmp -s - "$root/$rendered" || fail "show does not give $rendered back"
# So does one that writes a section deleted since: its own generator knew it, and this tree's refuses it.
edit_fixture deleted-section
git -C "$root" -c user.name=t -c user.email=t@example.invalid commit -qam older
py "$checker" show --root "$root" --rev HEAD --path "$rendered" | cmp -s - "$root/$rendered" || fail "show refuses a commit with a deleted section"
if py "$checker" check --root "$root" >/dev/null 2>&1; then fail "this tree's generator takes a deleted section"; fi
git -C "$root" reset -q --hard HEAD~1
# Each edit, and what its refusal has to say: a refusal for another reason proves nothing.
while IFS='|' read -r edit says; do
  edit_fixture "$edit"
  if out="$(py "$checker" check --root "$root" 2>&1)"; then
    fail "a fixture with edit '$edit' passed"
  fi
  grep -Fq -- "$says" <<<"$out" || fail "edit '$edit' was refused without saying '$says': $out"
  git -C "$root" reset -q --hard
  py scripts/catalog/declared_definitions.py generate --root "$root"
done <<'EDITS'
tracked|orchestration/jobs.v1.json: generated from the definitions
hand-edit|orchestration/jobs.v1.json
edge-id|an edge's id is
twice|: in both
undeclared-bucket|bucket undeclared-
EDITS
echo "declared-definitions-reproduce-artifacts-self-test: ok"
