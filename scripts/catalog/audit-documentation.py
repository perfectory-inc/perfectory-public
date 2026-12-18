#!/usr/bin/env python3
"""Audit repository documentation without changing its source files.

`--check --strict` is the gate: metadata, the `doc_type` vocabulary, Korean prose and unreferenced
drafts. Links are lychee's alone (scripts/ci/lychee-docs.sh, the docs workflow). The report itself
is not committed (root ADR-0176): it carried a row and a total per document, so every PR that added one rewrote the same lines and conflicted with
every other. It is printed on demand (`--output PATH` writes it) and CI puts it in the job summary.
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
from collections import Counter, defaultdict
from pathlib import Path


ROOT = Path(__file__).resolve().parents[2]
REQUIRED_METADATA = ("status", "owner", "doc_type", "last_reviewed")
# The `doc_type` vocabulary, owned here because prose could not keep it.
#
# It was stated twice and neither statement matched the tree: the lifecycle guide listed six values,
# ADR-0009's metadata template listed seven including `record`, which nothing uses, and both omitted
# `README` — the most common value in the repository by a wide margin — along with `documentation`,
# `roadmap`, and `convention`. Nothing compared any of the three, because the audit only ever
# checked that the key was present, never what it said.
#
# `documentation` is admitted under protest. Twenty-eight files carry it and it classifies nothing —
# `intelligence-platform/docs/architecture.md` is an architecture document wearing it. Narrowing
# those is one judgment per file and is tracked in the roadmap rather than guessed at here.
ALLOWED_DOC_TYPES = frozenset(
    {
        "README",
        "adr",
        "architecture",
        "catalog",
        "convention",
        "documentation",
        "guide",
        "reference",
        "roadmap",
        "runbook",
    }
)
LEGAL_NAMES = {"LICENSE", "LICENSE.md", "LICENSE.txt", "THIRD_PARTY_NOTICES.md"}
NARRATIVE_SUFFIXES = {".md", ".mdx", ".rst", ".adoc"}
ENGLISH_SENTENCE_STARTS = (
    "The ", "This ", "These ", "When ", "If ", "For ", "To ", "Use ",
    "Run ", "Before ", "After ", "Only ", "Each ", "A ", "An ", "Do ",
    "Never ", "Keep ", "Ensure ", "With ", "Where ", "Once ", "It ",
    "By ", "As ", "All ", "No ",
    "Consumers ", "Producers ", "Partition ", "Runtime ", "Canonical ",
    "Dynamic ", "Static ", "Artifact ", "Request ", "Every ", "Any ",
)
ENGLISH_PROSE_WORDS = {
    "the", "this", "these", "that", "those", "and", "or", "but", "for", "from", "with",
    "without", "into", "through", "before", "after", "when", "while", "where", "which",
    "who", "what", "must", "should", "may", "can", "cannot", "only", "every", "each",
    "all", "any", "one", "two", "three", "new", "old", "use", "uses", "used", "keep",
    "keeps", "require", "requires", "required", "return", "returns", "read", "write", "writes",
    "select", "selects", "contains", "include", "includes", "remain", "remains", "does", "not",
    "is", "are", "was", "were", "be", "being", "has", "have", "will", "would", "because",
    "so", "than", "then", "also", "same", "different", "their", "its",
    "product", "products", "service", "services", "consume", "consumes", "published", "owner",
    "data", "contract", "reads", "state", "source", "system",
}
INTENTIONAL_DUPLICATE_REASONS = {
    "agents.md": "루트 규칙을 영역별로 상속하는 에이전트 라우터",
    "claude.md": "루트 규칙을 영역별 도구에 연결하는 라우터",
    "glossary.md": "전역 용어집과 제품 도메인 용어집의 책임 분리",
    "pipeline-graph.v1.json": "Foundation 카탈로그 정본과 공개 OpenAPI 계약의 분리",
    "traffic-auth-policy-registry.v1.json": "Foundation·Gongzzang이 각자 소유하는 정책 계약",
}


DOC_SUFFIXES = {".md", ".mdx", ".rst", ".adoc", ".json", ".yaml", ".yml"}
ROOT_DOC_NAMES = {
    "README.md",
    "AGENTS.md",
    "CLAUDE.md",
    "CONTRIBUTING.md",
    "SECURITY.md",
    "THIRD_PARTY_NOTICES.md",
}
# Area dir -> owner name, from the one area registry (scripts/guard/area-registry.sh).
AREA_OWNERS = {
    area["dir"]: area["title"]
    for area in json.loads((ROOT / "tools/areas.contract.json").read_text(encoding="utf-8"))[
        "areas"
    ]
}


def tracked_paths() -> list[Path]:
    result = subprocess.run(
        ["git", "ls-files", "-co", "--exclude-standard", "-z"],
        cwd=ROOT,
        check=True,
        stdout=subprocess.PIPE,
    )
    paths = []
    for raw in result.stdout.split(b"\0"):
        if not raw:
            continue
        path = Path(raw.decode("utf-8"))
        if "docs/superpowers" in path.as_posix():
            continue
        if not (ROOT / path).is_file():
            continue
        if path.suffix.lower() not in DOC_SUFFIXES:
            continue
        if "node_modules" in path.parts or "target" in path.parts:
            continue
        if "docs" in path.parts or path.name in ROOT_DOC_NAMES or path.name == "README.md":
            paths.append(path)
    return sorted(set(paths), key=lambda path: path.as_posix().lower())


def owner_for(path: Path) -> str:
    parts = path.parts
    area = "/".join(parts[:2])
    if area in AREA_OWNERS:
        return AREA_OWNERS[area]
    if parts[0] == "tools":
        return "Repository tooling"
    if parts[0] == ".github":
        return "Repository CI"
    return "Monorepo"


def type_for(path: Path) -> str:
    name = path.name.lower()
    parts = {part.lower() for part in path.parts}
    if name == "agents.md":
        return "agent rules"
    if name == "readme.md":
        return "README"
    if ".example." in name:
        return "fixture"
    if ".draft." in name:
        return "draft"
    if "adr" in parts:
        return "ADR"
    if ".proof." in name or "evidence" in name:
        return "evidence"
    if "runbooks" in parts:
        return "runbook"
    if "architecture" in parts:
        return "architecture"
    if "roadmap" in parts:
        return "roadmap"
    if "guides" in parts:
        return "guide"
    if "conventions" in parts:
        return "convention"
    if "governance" in parts:
        return "governance"
    if "compliance" in parts:
        return "compliance"
    if "openapi" in parts or "schemas" in parts or "contracts" in parts:
        return "contract"
    if any(part in parts for part in {"catalog", "reference", "data-quality", "db", "events", "observability", "security"}):
        return "reference"
    return "documentation"


def status_for(path: Path) -> str:
    name = path.name.lower()
    parts = {part.lower() for part in path.parts}
    if ".example." in name:
        return "fixture"
    if ".draft." in name:
        return "review required"
    if ".proof." in name or ("evidence" in name and "adr" not in parts):
        return "evidence"
    try:
        text = (ROOT / path).read_text(encoding="utf-8-sig")
    except OSError:
        return "unknown"
    for line in text.splitlines()[:12]:
        if line.strip().lower().startswith("status:"):
            return clean_status(line.split(":", 1)[1].strip().strip("'\""))
        if line.strip().lower().startswith("- status:"):
            return clean_status(line.split(":", 1)[1].strip().strip("'\""))
    return "current"


def clean_status(value: str) -> str:
    return re.sub(r"\[([^\]]+)\]\([^)]*\)", r"\1", value)


def parse_frontmatter(text: str) -> dict[str, str]:
    lines = text.splitlines()
    if not lines or lines[0].strip() != "---":
        return {}
    values: dict[str, str] = {}
    for line in lines[1:]:
        if line.strip() == "---":
            break
        match = re.match(r"^([A-Za-z0-9_-]+):\s*(.*?)\s*$", line)
        if match:
            values[match.group(1)] = match.group(2).strip("'\"")
    return values


def prose_only(text: str) -> str:
    lines = text.splitlines()
    if lines and lines[0].strip() == "---":
        for index in range(1, len(lines)):
            if lines[index].strip() == "---":
                lines = lines[index + 1 :]
                break
    in_fence = False
    prose: list[str] = []
    for line in lines:
        if line.strip().startswith("```") or line.strip().startswith("~~~"):
            in_fence = not in_fence
            continue
        if not in_fence:
            prose.append(line)
    value = "\n".join(prose)
    value = re.sub(r"<!--.*?-->", " ", value, flags=re.DOTALL)
    value = re.sub(r"`[^`]*`", " ", value)
    value = re.sub(r"\[[^\]]*\]\([^)]*\)", " ", value)
    value = re.sub(r"https?://\S+", " ", value)
    return value


def classify_language(text: str) -> str:
    prose = prose_only(text)
    hangul = len(re.findall(r"[가-힣]", prose))
    latin = len(re.findall(r"[A-Za-z]", prose))
    if hangul == 0 and latin == 0:
        return "none"
    if hangul == 0:
        return "english"
    if latin == 0 or latin < hangul * 1.2:
        return "korean"
    return "mixed"


def duplicate_basenames(paths: list[Path]) -> dict[str, list[Path]]:
    grouped: defaultdict[str, list[Path]] = defaultdict(list)
    for path in paths:
        if path.name.lower() == "readme.md":
            continue
        grouped[path.name.lower()].append(path)
    return {
        name: values
        for name, values in sorted(grouped.items())
        if len(values) > 1 and name not in INTENTIONAL_DUPLICATE_REASONS
    }


def intentional_duplicate_basenames(paths: list[Path]) -> dict[str, list[Path]]:
    grouped: defaultdict[str, list[Path]] = defaultdict(list)
    for path in paths:
        name = path.name.lower()
        if name in INTENTIONAL_DUPLICATE_REASONS:
            grouped[name].append(path)
    return {
        name: values
        for name, values in sorted(grouped.items())
        if len(values) > 1
    }


def metadata_is_failure(status: str) -> bool:
    """Whether a metadata status should fail `--strict`.

    The report has three outcomes, not two: compliant, exempt by an audit rule, and missing.
    `--strict` used to fail everything that was not literally "ok", which counted every machine
    contract, legal text, draft, ADR, and agent router as a violation — 135 of them. That made the
    ratchet unflippable and hid the real number, so the exemption concept existed in the report and
    nowhere else. Exemptions are decided in `metadata_status`; this is the only place that reads
    them back.
    """
    return status != "ok" and not status.startswith("not applicable")


def metadata_status(path: Path, text: str) -> str:
    """Return metadata audit status, respecting ADR and machine-contract rules."""
    narrative = prose_only(text)
    if path.suffix.lower() not in NARRATIVE_SUFFIXES:
        return "not applicable: machine contract"
    if path.name in LEGAL_NAMES:
        return "not applicable: legal text"
    if ".draft." in path.name.lower() or re.search(
        r"^\s*(?:status|상태)\s*$|^\s*(?:[-|]\s*)?(?:\*\*)?(?:status|상태)(?:\*\*)?\s*[:|]\s*draft\b",
        narrative,
        flags=re.IGNORECASE | re.MULTILINE,
    ):
        return "not applicable: draft"
    if path.name.lower() != "readme.md" and "adr" in {part.lower() for part in path.parts} and re.search(
        r"^\s*(?:[-|]\s*)?(?:\*\*)?(?:status|상태)(?:\*\*)?\s*[:|]|^##+\s+(?:status|상태)\s*$",
        narrative,
        flags=re.IGNORECASE | re.MULTILINE,
    ):
        return "not applicable: ADR fields"
    if path.name.lower() in {"agents.md", "claude.md"}:
        return "not applicable: agent router"
    frontmatter = parse_frontmatter(text)
    missing = [key for key in REQUIRED_METADATA if key not in frontmatter]
    if missing:
        return "missing: " + ", ".join(missing)
    declared = frontmatter["doc_type"]
    if declared not in ALLOWED_DOC_TYPES:
        # Reported as a metadata failure rather than a separate outcome: a document filed under a
        # type nothing recognises is as unfindable as one with no type at all.
        return f"missing: doc_type '{declared}' is not one of {', '.join(sorted(ALLOWED_DOC_TYPES))}"
    return "ok"


def local_targets(source: Path, text: str, known: set[Path]) -> list[Path]:
    targets: list[Path] = []
    for raw in re.findall(r"\[[^\]]+\]\(([^)]+)\)", text):
        target = raw.strip().split("#", 1)[0].split("?", 1)[0]
        if not target or target.startswith(("#", "http:", "https:", "mailto:")):
            continue
        candidate = (ROOT / target.lstrip("/")) if target.startswith("/") else (ROOT / source.parent / target)
        candidate = candidate.resolve()
        try:
            relative = candidate.relative_to(ROOT).as_posix()
        except ValueError:
            continue
        normalised = Path(relative)
        if normalised in known:
            targets.append(normalised)
    return targets


def policy_violations() -> list[tuple[Path, str]]:
    """Find pseudo-path references."""
    paths = tracked_paths()
    violations: list[tuple[Path, str]] = []
    for path in paths:
        text = (ROOT / path).read_text(encoding="utf-8-sig")
        if path.name.lower() != "claude.md":
            for match in re.finditer(r"@(?:docs/|README)", text, flags=re.IGNORECASE):
                violations.append((path, f"비표준 문서 참조: {match.group(0)}"))
    return violations


def audit_rows() -> list[dict[str, object]]:
    paths = tracked_paths()
    known = set(paths)
    inbound = Counter()
    texts: dict[Path, str] = {}
    for path in paths:
        text = (ROOT / path).read_text(encoding="utf-8-sig")
        texts[path] = text
        inbound.update(local_targets(path, text, known))
    rows: list[dict[str, object]] = []
    for path in paths:
        rows.append(
            {
                "path": path,
                "owner": owner_for(path),
                "doc_type": type_for(path),
                "status": status_for(path),
                "language": classify_language(texts[path]),
                "metadata": metadata_status(path, texts[path]),
                "inbound": inbound[path],
            }
        )
    return rows


def human_language_violations(rows: list[dict[str, object]]) -> list[dict[str, object]]:
    """Return maintained narrative documents that contain no Korean prose."""
    return [
        row
        for row in rows
        if row["language"] == "english" and row["metadata"] == "ok"
    ]


def english_sentence_violations(rows: list[dict[str, object]]) -> list[tuple[Path, int, str]]:
    """Find full English narrative sentences/paragraphs in maintained Markdown.

    Technical identifiers, tables, quotes, and fenced examples are excluded. A
    paragraph is prose when it has enough ordinary English function words and no
    Hangul; this catches English bullets even when they do not start with a fixed
    sentence prefix.
    """
    violations: list[tuple[Path, int, str]] = []
    for row in rows:
        if row["metadata"] != "ok":
            continue
        path = row["path"]
        assert isinstance(path, Path)
        text = (ROOT / path).read_text(encoding="utf-8-sig")
        in_fence = False
        in_frontmatter = text.splitlines()[:1] == ["---"]
        paragraph: list[tuple[int, str]] = []

        def flush_paragraph(paragraph: list[tuple[int, str]], path: Path) -> None:
            if not paragraph:
                return
            number, raw = paragraph[0]
            raw_candidate = " ".join(item.strip() for _, item in paragraph)
            candidate = raw_candidate
            candidate = re.sub(r"^(?:[-*+]\s+|\d+[.)]\s+|>\s+)+", "", candidate)
            candidate = re.sub(r"\[([^]]+)\]\([^)]*\)", r"\1", candidate)
            code_heavy = len(re.findall(r"`[^`]*`|https?://\S+|[A-Za-z0-9_./:-]+\.(?:rs|ts|tsx|md|json|yaml|yml|toml|sql)", candidate))
            candidate = re.sub(r"`[^`]*`", "", candidate)
            candidate = re.sub(r"[*_]+", "", candidate)
            if candidate.startswith(("**Files", "Files:", "Files ")):
                return
            words = re.findall(r"[A-Za-z]+(?:'[A-Za-z]+)?", candidate)
            lowered = {word.lower() for word in words}
            common = len(lowered & ENGLISH_PROSE_WORDS)
            ascii_letters = sum(char.isalpha() and ord(char) < 128 for char in candidate)
            starts_like_english = candidate.startswith(ENGLISH_SENTENCE_STARTS)
            sentence_like = candidate.rstrip().endswith((".", "!", "?", ":")) or (starts_like_english and len(words) >= 14)
            is_prose = (
                len(words) >= 10
                and common >= 3
                and ascii_letters >= 24
                and not re.search(r"[가-힣]", candidate)
                and (starts_like_english or common >= 5)
                and sentence_like
            )
            if is_prose and (code_heavy == 0 or len(words) >= 18) and len(re.findall(r"[/=:{}<>]", candidate)) <= max(8, len(words) // 2):
                violations.append((path, number, raw.strip()))

        for number, line in enumerate(text.splitlines(), 1):
            stripped = line.strip()
            if in_frontmatter:
                if number > 1 and stripped == "---":
                    in_frontmatter = False
                continue
            if stripped.startswith(("```", "~~~")):
                flush_paragraph(paragraph, path)
                paragraph.clear()
                in_fence = not in_fence
                continue
            if in_fence or not stripped or stripped.startswith(("|", ">", "#")):
                flush_paragraph(paragraph, path)
                paragraph.clear()
                continue
            paragraph.append((number, stripped))
        flush_paragraph(paragraph, path)
    return violations


def review_reference_violations(rows: list[dict[str, object]]) -> list[dict[str, object]]:
    """Return proposed/draft documents that have no inbound documentation reference."""
    return [
        row
        for row in rows
        if (
            str(row["status"]).lower() in {"proposed", "review required"}
            or ".draft." in str(row["path"]).lower()
        )
        and int(row["inbound"]) == 0
    ]


def render(rows: list[dict[str, object]], violations: list[tuple[Path, str]]) -> str:
    language_counts = Counter(str(row["language"]) for row in rows)
    metadata_counts = Counter(
        "ok" if row["metadata"] == "ok" else
        "not_applicable" if str(row["metadata"]).startswith("not applicable:") else
        "missing"
        for row in rows
    )
    human_english = sum(
        1
        for row in rows
        if row["language"] == "english" and row["metadata"] == "ok"
    )
    human_mixed = sum(
        1
        for row in rows
        if row["language"] == "mixed" and row["metadata"] == "ok"
    )
    english_sentences = english_sentence_violations(rows)
    review_orphans = review_reference_violations(rows)
    paths = [row["path"] for row in rows]
    duplicates = duplicate_basenames(paths)  # type: ignore[arg-type]
    intentional_duplicates = intentional_duplicate_basenames(paths)  # type: ignore[arg-type]
    lines = [
        "<!-- Rendered on demand: python3 scripts/catalog/audit-documentation.py (not committed, root ADR-0176) -->",
        "",
        "# perfectory 문서 감사 보고서",
        "",
        "> 이 파일은 문서 정리 작업용 자동 보고서입니다. 문서의 정본이 아닙니다.",
        "",
        "## 요약",
        "",
        f"- 감사 문서: **{len(rows)}개**",
        f"- 언어 분류: **{dict(sorted(language_counts.items()))}**",
        f"- 한글화 대상 유지 문서: **영문 전용 {human_english}개 / 혼합 표기 {human_mixed}개** (기계 계약·라우터·법률 예외 제외)",
        f"- 유지 문서의 명백한 영문 문장: **{len(english_sentences)}개**",
        f"- 메타데이터: **{metadata_counts['ok']}개 정상 / {metadata_counts['missing']}개 누락 / {metadata_counts['not_applicable']}개 해당 없음**",
        f"- 중복 파일명 후보: **{len(duplicates)}개**",
        f"- 링크·참조 위반: **{len(violations)}개**",
        f"- 승인 전 문서 유입 링크 0건: **{len(review_orphans)}개**",
        "",
        "## 언어·메타데이터별 목록",
        "",
        "| 경로 | 소유자 | 유형 | 상태 | 언어 | 메타데이터 | 유입 링크 |",
        "|---|---|---|---|---|---|---:|",
    ]
    for row in rows:
        path = row["path"].as_posix()  # type: ignore[union-attr]
        values = [
            f"`{path}`",
            str(row["owner"]),
            str(row["doc_type"]),
            str(row["status"]),
            str(row["language"]),
            str(row["metadata"]),
            str(row["inbound"]),
        ]
        lines.append("| " + " | ".join(value.replace("|", "\\|") for value in values) + " |")
    lines += ["", "## 중복 파일명 후보", ""]
    if duplicates:
        for name, values in duplicates.items():
            lines.append(f"- `{name}`")
            lines.extend(f"  - `{value.as_posix()}`" for value in values)
    else:
        lines.append("- 없음")
    lines += [
        "",
        "## 해석 규칙",
        "",
        "- `korean`: 한글 설명 중심",
        "- `english`: 한글 문장이 없는 영문 설명 중심",
        "- `mixed`: 한글 설명과 원래 표기를 보존한 기술 표현이 함께 존재",
        "- 코드 블록·명령어·URL·식별자는 언어 판정에서 제외",
        "- README 파일명 중복은 영역별 진입점이므로 중복 후보에서 제외",
        "- `CLAUDE.md`의 도구 전용 `@AGENTS.md` 지시는 허용",
        "",
    ]
    lines += ["## 명백한 영문 서술 문장", ""]
    if english_sentences:
        lines.extend(
            f"- `{path.as_posix()}:{line}` — {sentence}"
            for path, line, sentence in english_sentences
        )
    else:
        lines.append("- 없음")
    lines.append("")
    lines += ["## 링크·참조 위반", ""]
    if violations:
        lines.extend(f"- `{path.as_posix()}` — {message}" for path, message in violations)
    else:
        lines.append("- 없음")
        lines.append("")
    lines.extend(["## 의도적으로 범위를 나눈 같은 파일명", ""])
    if intentional_duplicates:
        for name, duplicate_paths in intentional_duplicates.items():
            lines.append(f"- `{name}` — {INTENTIONAL_DUPLICATE_REASONS[name]}")
            for path in duplicate_paths:
                lines.append(f"  - `{path.as_posix()}`")
    else:
        lines.append("- 없음")
    lines.append("")
    lines.extend(["## 승인 전 문서 참조 위반", ""])
    if review_orphans:
        lines.extend(
            f"- `{row['path'].as_posix()}` — 제안/초안 문서는 README·설계 문서에서 참조되어야 합니다."
            for row in review_orphans
        )
    else:
        lines.append("- 없음")
    lines.append("")
    return "\n".join(lines)


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--check", action="store_true", help="fail on link, language and draft violations")
    parser.add_argument("--strict", action="store_true", help="fail on missing or unknown metadata")
    parser.add_argument("--output", type=Path, help="write the report here instead of printing it")
    args = parser.parse_args()
    # Computed once: every check below reads the same rows, and recomputing them per check made the
    # pre-push hook spend most of its time re-reading the same five hundred files.
    rows = audit_rows()
    if not (args.check or args.strict):
        rendered = render(rows, policy_violations())
        if args.output:
            args.output.parent.mkdir(parents=True, exist_ok=True)
            args.output.write_text(rendered, encoding="utf-8", newline="\n")
        else:
            sys.stdout.reconfigure(encoding="utf-8")
            sys.stdout.write(rendered)
        return 0
    if args.strict:
        failures = [row for row in rows if metadata_is_failure(str(row["metadata"]))]
        if failures:
            print(
                f"documentation metadata missing in {len(failures)} file(s):",
                file=sys.stderr,
            )
            for row in failures:
                print(f"  {row['path']}: {row['metadata']}", file=sys.stderr)
            return 1
    if args.check:
        # Ratchets on documentation debt and drift warnings (documentation_ratchets.py). They run
        # first so a link or language failure below does not hide a new dead reference.
        sys.path.insert(0, str(Path(__file__).resolve().parent))
        import documentation_ratchets

        if documentation_ratchets.main([]) != 0:
            return 1
        violations = policy_violations()
        if violations:
            for path, message in violations:
                print(f"documentation policy violation: {path}: {message}", file=sys.stderr)
            return 1
        language_failures = human_language_violations(rows)
        if language_failures:
            for row in language_failures:
                print(
                    f"documentation language violation: {row['path']}: 유지 문서는 한글 설명이 필요합니다.",
                    file=sys.stderr,
                )
            return 1
        sentence_failures = english_sentence_violations(rows)
        if sentence_failures:
            for path, line, _sentence in sentence_failures:
                print(
                    f"documentation language violation: {path}:{line}: 영문 서술 문장은 한글로 작성해야 합니다.",
                    file=sys.stderr,
                )
            return 1
        review_orphans = review_reference_violations(rows)
        if review_orphans:
            for row in review_orphans:
                print(
                    f"unreferenced proposed/draft document: {row['path']}",
                    file=sys.stderr,
                )
            return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
