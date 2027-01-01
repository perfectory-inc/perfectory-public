"""Fault injection for the pipeline graph: omissions, duplicates, owner growth and dangling edges."""

from copy import deepcopy
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

from pipeline_graph import reconcile_inputs, CONTRACTS, ENDPOINTS, FOUNDATION, GRAPH, ROOT, load_json, migration_tables


def write_json(path: Path, value: dict) -> None:
    path.write_text(json.dumps(value, ensure_ascii=False, indent=2) + "\n", encoding="utf-8", newline="")


# A parcel-source edge resolved by its own step.
RESOLVED_ELSEWHERE = "source-courtauction-go-kr-to-silver-court-auction-sale-result"


def strip_resolver(graph: dict) -> None:
    """Take the place-identity resolver off a parcel edge (경매 매각결과)."""
    edge = next(e for e in graph["edges"] if e["id"] == RESOLVED_ELSEWHERE)
    edge["via"] = [step for step in edge["via"]
                   if "place_identity_resolver" not in step and "place_identity_stage" not in step and "address_pnu" not in step]


def drop_pnu_resolution(graph: dict) -> None:
    """A Rust-resolved parcel edge loses its declared exemption: it must still be rejected, even
    though its silver table has no pnu_basis/`*_pnu_raw` column the old heuristic keyed on — this is
    the stronger invariant (every pnu-bearing silver source must resolve)."""
    next(e for e in graph["edges"] if e.get("pnu_resolution")).pop("pnu_resolution")


def blank_pnu_resolution(graph: dict) -> None:
    """An un-reasoned (blank) exemption is not an exemption (planted on an edge its own step resolves so only the
    empty-reason diagnostic fires)."""
    next(e for e in graph["edges"] if e["id"] == RESOLVED_ELSEWHERE)["pnu_resolution"] = "   "


def pnu_resolution_off_a_parcel_edge(graph: dict) -> None:
    """The exemption marker is meaningless anywhere but a parcel-source feeds edge."""
    next(e for e in graph["edges"] if e.get("relation") != "feeds")["pnu_resolution"] = "x"


def drop_place_edge(graph: dict) -> None:
    """A parcel source Gold stops reading its places."""
    graph["edges"] = [e for e in graph["edges"] if e["id"] != "gold-place-number-to-gold-parcel-real-transaction"]


class TheGraphCoversEveryDataset(unittest.TestCase):
    def test_every_planted_fault_is_refused(self) -> None:
        plant_faults()


def plant_faults() -> None:
    baseline = load_json(ROOT / GRAPH)
    with tempfile.TemporaryDirectory(prefix="pipeline-graph-self-test-") as temporary:
        root = Path(temporary)
        paths = reconcile_inputs(ROOT)
        for path in paths:
            (root / path).parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(ROOT / path, root / path)

        def check(label: str, diagnostic: str | None = None) -> None:
            result = subprocess.run([sys.executable, str(ROOT / "scripts/catalog/pipeline_graph.py"), str(root)],
                                    capture_output=True, text=True, encoding="utf-8", check=False)
            if diagnostic is None:
                assert result.returncode == 0, result.stdout + result.stderr
                print(result.stdout.strip())
            else:
                assert result.returncode == 1 and diagnostic in result.stderr, (label, result.returncode, result.stdout, result.stderr)
                print(f"REJECTED {label}: exit=1 ({diagnostic})")

        check("baseline")
        cases = [
            ("(a) missing source group", "source groups", lambda g: g["nodes"].remove(next(n for n in g["nodes"] if n["type"] == "source_group"))),
            ("(b) missing Silver table", "lakehouse tables", lambda g: g["nodes"].remove(next(n for n in g["nodes"] if n["type"] == "silver_table"))),
            ("(b) missing Gold table", "lakehouse tables", lambda g: g["nodes"].remove(next(n for n in g["nodes"] if n["type"] == "gold_table"))),
            ("(c) missing serving table", "serving tables", lambda g: next(n for n in g["nodes"] if n["type"] == "serving_group")["tables"].pop()),
            ("(c) duplicate serving table", "duplicates=", lambda g: next(n for n in g["nodes"] if n["type"] == "serving_group")["tables"].append(next(n for n in g["nodes"] if n["type"] == "serving_group")["tables"][0])),
            ("(d) dangling edge", "edge endpoints", lambda g: g["edges"][0].update(to="does-not-exist")),
            ("missing executable", "edge via", lambda g: g["edges"][0].pop("via")),
            ("invented executable", "unknown via", lambda g: g["edges"][0].update(via=["invented-command"])),
            ("parcel source skips the resolver", "skips the place-identity resolver", strip_resolver),
            ("rust-resolved table loses its exemption", "skips the place-identity resolver", drop_pnu_resolution),
            ("empty pnu_resolution", "empty pnu_resolution", blank_pnu_resolution),
            ("pnu_resolution off a parcel edge", "non-parcel-source edge", pnu_resolution_off_a_parcel_edge),
            ("parcel source Gold without its places",
             "from none of gold.place_number, gold.place_id_bridge: gold.parcel_real_transaction", drop_place_edge),
            ("wrong source selector", "edge source selector", lambda g: next(e for e in g["edges"] if "source_slugs" in e).update(source_slugs=["nonexistent-source"])),
            # W101c 2026-12-02: a collector that lands only some of its group's Bronze names it, from that group.
            ("wrong scheduler selector", "edge source selector", lambda g: next(e for e in g["edges"] if e["relation"] == "schedules" and "source_slugs" in e).update(source_slugs=["nonexistent-source"])),
            ("selector on a non-source edge", "endpoint selector outside", lambda g: next(e for e in g["edges"] if e["relation"] == "serves").update(source_slugs=["vworldkr__parcel"])),
            ("(a) extra source group", "source groups", lambda g: next(n for n in g["nodes"] if n["type"] == "source_group").update(endpoint_catalog_group="nonexistent-group")),
            ("(a) duplicate source group", "source groups", lambda g: g["nodes"].append({**next(n for n in g["nodes"] if n["type"] == "source_group"), "id": "extra-group"})),
            ("(b) extra lakehouse table", "lakehouse tables", lambda g: next(n for n in g["nodes"] if n["type"] == "silver_table").update(table_name="silver.nonexistent_table")),
            ("(b) duplicate lakehouse table", "lakehouse tables", lambda g: g["nodes"].append({**next(n for n in g["nodes"] if n["type"] == "gold_table"), "id": "extra-gold"})),
            ("(b) wrong table layer", "wrong table type", lambda g: next(n for n in g["nodes"] if n["type"] == "gold_table").update(type="silver_table")),
            ("(c) extra serving table", "serving tables", lambda g: next(n for n in g["nodes"] if n["type"] == "serving_group")["tables"].append("catalog.nonexistent_table")),
            ("(d) dangling source", "edge endpoints", lambda g: g["edges"][0].update({"from": "does-not-exist"})),
            ("unknown node type", "unknown node type", lambda g: g["nodes"][0].update(type="invented_type")),
            ("invented contract-only lane", "invented lane", lambda g: next(n for n in g["nodes"] if n["id"] == g["edges"][0]["to"]).update(status="contract_only")),
            ("duplicate node ID", "node IDs", lambda g: g["nodes"].append(deepcopy(g["nodes"][0]))),
            ("old schema", "schema_version", lambda g: g.update(schema_version="foundation-platform.pipeline_graph.v1")),
        ]
        for label, diagnostic, mutate in cases:
            graph = deepcopy(baseline)
            mutate(graph)
            write_json(root / GRAPH, graph)
            check(label, diagnostic)
        write_json(root / GRAPH, baseline)

        # A parcel source's Gold that loses its place_id column is refused.
        contracts = load_json(root / CONTRACTS)
        deals = contracts["contracts"]["gold.parcel_real_transaction"]
        deals["columns"] = [c for c in deals["columns"] if c["name"] != "place_id"]
        write_json(root / CONTRACTS, contracts)
        check("parcel source Gold without place_id", "carries no place_id: gold.parcel_real_transaction")
        shutil.copyfile(ROOT / CONTRACTS, root / CONTRACTS)

        endpoints = load_json(root / ENDPOINTS)
        added = deepcopy(endpoints["endpoints"][0])
        added.update(group="new_owner_group", endpoint_slug="new-endpoint")
        endpoints["endpoints"].append(added)
        write_json(root / ENDPOINTS, endpoints)
        check("(a) new endpoint owner group", "source groups")
        shutil.copyfile(ROOT / ENDPOINTS, root / ENDPOINTS)

        # A not-collected endpoint names a true reason (not a false signal).
        def decision_case(label: str, diagnostic: str, mutate) -> None:
            doc = load_json(ROOT / ENDPOINTS)
            mutate(doc["endpoints"])
            write_json(root / ENDPOINTS, doc)
            check(label, diagnostic)
            shutil.copyfile(ROOT / ENDPOINTS, root / ENDPOINTS)

        def first(endpoints: list[dict], lane: str) -> dict:
            return next(e for e in endpoints if e["source_acquisition_lane"] == lane)

        def collected(endpoints: list[dict]) -> dict:
            slugs = {slug for e in baseline["edges"] if e["status"] == "implemented" for slug in e.get("source_slugs", [])}
            return next(e for e in endpoints if e["bronze"]["source_slug"] in slugs)

        decision_case("refused endpoint without a reason", "names no collection_decision",
                      lambda eps: first(eps, "disabled_api_duplicate").pop("collection_decision"))
        decision_case("unknown verdict", "unknown collection_decision verdict",
                      lambda eps: first(eps, "disabled_api_duplicate")["collection_decision"].update(verdict="later"))
        decision_case("blank reason", "gives no reason",
                      lambda eps: first(eps, "disabled_api_duplicate")["collection_decision"].update(reason_ko=" "))
        decision_case("collected endpoint that says it is not", "still says it is not collected",
                      lambda eps: collected(eps).update(collection_decision=deepcopy(first(eps, "disabled_api_duplicate")["collection_decision"])))
        contracts = load_json(root / CONTRACTS)
        contracts["contracts"]["silver.new_owner_table"] = {"table_name": "silver.new_owner_table"}
        write_json(root / CONTRACTS, contracts)
        check("(b) new contract owner table", "lakehouse tables")
        shutil.copyfile(ROOT / CONTRACTS, root / CONTRACTS)
        # Code that names a table no contract declares, once a language; a comment or a test may.
        gone = "silver.gone_table"
        for name, code, aside in [
            ("crates/self-test/src/lib.rs", f'const READS: &str = "{gone}";\n',
             f'// "{gone}"\n#[cfg(test)]\nmod tests {{\n    const READS: &str = "{gone}";\n}}\n'),
            ("orchestration/foundation_dagster/self_test.py", f'READS = "{gone}"\n', f'# "{gone}"\n'),
            ("datasets/self-test/document.sql", f"SELECT * FROM {gone}__current\n", f"-- {gone}\n"),
            ("datasets/self-test/dataset.yaml", f"reads:\n  rows:\n    table: {gone}\n", f"# table: {gone}\n"),
        ]:
            path = root / FOUNDATION / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(aside, encoding="utf-8", newline="")
            check(f"an aside of {path.name} names a table that is gone")
            path.write_text(code, encoding="utf-8", newline="")
            check(f"{path.name} names a table that is gone", f"{name} names {gone}")
            path.unlink()
        migration = root / FOUNDATION / "migrations/99990101000000_graph_self_test.sql"
        migration.write_text('CREATE\nUNLOGGED TABLE IF NOT EXISTS catalog.new_owner_table (id integer);\n', encoding="utf-8", newline="")
        check("(c) new migration owner table", "serving tables")
        migration.write_text('-- CREATE TABLE catalog.comment_only (id integer);\n/* CREATE TABLE catalog.comment_too (id integer); */\n', encoding="utf-8", newline="")
        check("comments are not tables")
        # A serving copy created and later dropped nets to absent and stays
        # consistent with the graph, which never listed it.
        migration.write_text('CREATE TABLE catalog.retired_copy (id integer);\n'
                             'DROP TABLE IF EXISTS catalog.retired_copy;\n', encoding="utf-8", newline="")
        assert "catalog.retired_copy" not in migration_tables(root)
        check("dropped serving copy is reconciled")
        migration.write_text('DROP SCHEMA catalog;\n', encoding="utf-8", newline="")
        check("schema drop remains unsupported", "unsupported serving table lifecycle")
        migration.write_text('ALTER TABLE catalog.parcel_identifier RENAME TO parcel_identifier_archive;\n'
                             'CREATE TABLE catalog.parcel_identifier (id integer);\n', encoding="utf-8", newline="")
        tables = migration_tables(root)
        assert {"catalog.parcel_identifier", "catalog.parcel_identifier_archive"} <= tables
        check("renamed table must be represented", "serving tables")
        for statement in ['ALTER TABLE catalog.absent RENAME TO archived;',
                          'ALTER TABLE catalog.parcel_identifier RENAME TO bronze_object;']:
            migration.write_text(statement, encoding="utf-8", newline="")
            check("invalid rename", "invalid serving table rename")
        migration.write_text('ALTER TABLE catalog.parcel_identifier SET SCHEMA member;\n', encoding="utf-8", newline="")
        tables = migration_tables(root)
        assert "member.parcel_identifier" in tables and "catalog.parcel_identifier" not in tables
        check("moved table must be represented", "serving tables")
        migration.write_text('ALTER TABLE catalog.absent SET SCHEMA member;', encoding="utf-8", newline="")
        check("invalid move", "invalid serving table rename")
        migration.write_text('ALTER TABLE IF EXISTS catalog.parcel_identifier SET SCHEMA member;\n', encoding="utf-8", newline="")
        check("other schema move forms remain unsupported", "unsupported serving table lifecycle")
        migration.write_text('', encoding="utf-8", newline="")

        # Exercise rendering through the CLI, including both derived artifacts.
        (root / "docs").mkdir(exist_ok=True)
        renderer = ROOT / "scripts/catalog/render-pipeline-map.py"
        def render_check(*args: str) -> subprocess.CompletedProcess:
            return subprocess.run([sys.executable, str(renderer), "--root", str(root), *args],
                                  capture_output=True, text=True, encoding="utf-8", check=False)
        result = render_check()
        assert result.returncode == 0, result.stderr
        assert render_check("--check").returncode == 0
        output = root / "docs/data-pipeline-map.md"
        clean = output.read_bytes()
        assert b"\r" not in clean
        for content, label in [(clean + b"stale\n", "stale document"),
                               (clean.replace(b"\n", b"\r\n"), "CRLF document")]:
            output.write_bytes(content)
            result = render_check("--check")
            assert result.returncode == 1 and "stale pipeline map artifact" in result.stderr
            print(f"REJECTED {label}: exit=1 (stale pipeline map artifact)")
        output.write_bytes(clean)
        example = root / GRAPH.with_name("pipeline-graph.v1.example.json")
        example.write_bytes(b"{}\n")
        assert render_check("--check").returncode == 1
        print("REJECTED stale API example: exit=1 (stale pipeline map artifact)")
    # The published API schema and the registry migrate together.
    schemas = load_json(ROOT / FOUNDATION / "contracts/openapi/pipeline-graph.v1.json")["components"]["schemas"]
    assert baseline["schema_version"] in schemas["PipelineGraphResponse"]["properties"]["schema_version"]["enum"]
    assert {n["type"] for n in baseline["nodes"]} == set(schemas["PipelineGraphNode"]["properties"]["type"]["enum"])
    for node in baseline["nodes"]:
        assert set(schemas["PipelineGraphNode"]["required"]) <= node.keys(), node["id"]
    for edge in baseline["edges"]:
        assert set(schemas["PipelineGraphEdge"]["required"]) <= edge.keys(), edge["id"]
    print("OK pipeline-graph-covers-every-dataset-self-test")


if __name__ == "__main__":
    unittest.main()
