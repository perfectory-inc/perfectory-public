"""Fault injection for the pipeline graph: omissions, duplicates, owner growth and dangling edges."""

from copy import deepcopy
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

from pipeline_graph import reconcile, reconcile_inputs, TAKEOVER_VIA, CONTRACTS, ENDPOINTS, FOUNDATION, GRAPH, ROOT, load_json, migration_tables


def write_json(path: Path, value: dict) -> None:
    path.write_text(json.dumps(value, ensure_ascii=False, indent=2) + "\n", encoding="utf-8", newline="")


# A parcel-source edge resolved by its own step, not placed by the place-link engine: the 공매 edge was
# this sample until the engine took it over, where an exemption is refused outright.
RESOLVED_ELSEWHERE = "source-courtauction-go-kr-to-silver-court-auction-sale-result"


def strip_resolver(graph: dict) -> None:
    """Take the place-identity resolver off a parcel edge the place-link engine does not place (경매 매각결과)."""
    edge = next(e for e in graph["edges"] if e["id"] == RESOLVED_ELSEWHERE)
    edge["via"] = [step for step in edge["via"]
                   if "place_identity_resolver" not in step and "place_identity_stage" not in step and "address_pnu" not in step]


def drop_pnu_resolution(graph: dict) -> None:
    """A Rust-resolved parcel edge loses its declared exemption: it must still be rejected, even
    though its silver table has no pnu_basis/`*_pnu_raw` column the old heuristic keyed on — this is
    the stronger invariant (every pnu-bearing silver source must resolve)."""
    next(e for e in graph["edges"] if e.get("pnu_resolution")).pop("pnu_resolution")


def blank_pnu_resolution(graph: dict) -> None:
    """An un-reasoned (blank) exemption is not an exemption (planted on the 공매 edge so only the
    empty-reason diagnostic fires)."""
    next(e for e in graph["edges"] if e["id"] == RESOLVED_ELSEWHERE)["pnu_resolution"] = "   "


def pnu_resolution_off_a_parcel_edge(graph: dict) -> None:
    """The exemption marker is meaningless anywhere but a parcel-source feeds edge."""
    next(e for e in graph["edges"] if e.get("relation") != "feeds")["pnu_resolution"] = "x"


def exempt_an_engine_placed_source(graph: dict) -> None:
    """A source the place-link engine places keeps an exemption: the bridge places
    it, so the exemption is a stale rule."""
    next(e for e in graph["edges"] if e["to"] == "silver-land-use-plan" and e["from"].startswith("source-"))["pnu_resolution"] = "x"


def drop_place_id_bridge_edge(graph: dict) -> None:
    """A parcel source Gold stops reading the place-id bridge."""
    graph["edges"] = [e for e in graph["edges"] if e["id"] != "gold-place-id-bridge-to-gold-parcel-court-auction"]


def main() -> None:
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
            ("an engine-placed source keeps an exemption", "a source the place-link engine places", exempt_an_engine_placed_source),
            ("parcel source Gold without the bridge", "does not read gold.place_id_bridge: gold.parcel_court_auction",
             drop_place_id_bridge_edge),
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
            ("mismatched table binding", "runtime binding disagrees", lambda g: next(n for n in g["nodes"] if n["type"] == "silver_table")["runtime_bindings"][0].update(value="silver.wrong_table")),
            ("invented contract-only lane", "invented lane", lambda g: next(n for n in g["nodes"] if n["id"] == g["edges"][0]["to"]).update(status="contract_only")),
            # A table its lane took over has no producer and no reader left.
            ("a lane into a replaced table", "invented lane", lambda g: next(n for n in g["nodes"] if n["id"] == g["edges"][0]["to"]).update(unscheduled="replaced")),
            # §6-5: only the takeover's read may leave a replaced table; any other reader is invented.
            ("a replaced table's reader that is no takeover", "invented lane", lambda g: next(
                n for n in g["nodes"] if n["id"] == next(e for e in g["edges"] if e.get("via") == [TAKEOVER_VIA])["from"]
            ).update(unscheduled="replaced") or next(e for e in g["edges"] if e.get("via") == [TAKEOVER_VIA]).update(via=["elsewhere.rs"])),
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
        court = contracts["contracts"]["gold.parcel_court_auction"]
        court["columns"] = [c for c in court["columns"] if c["name"] != "place_id"]
        write_json(root / CONTRACTS, contracts)
        check("parcel source Gold without place_id", "carries no place_id: gold.parcel_court_auction")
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
        decision_case("decision record that does not exist", "names no decision record",
                      lambda eps: first(eps, "disabled_api_duplicate")["collection_decision"].update(decision="no-such-decision"))
        decision_case("blank reason", "gives no reason",
                      lambda eps: first(eps, "disabled_api_duplicate")["collection_decision"].update(reason_ko=" "))
        decision_case("collected endpoint that says it is not", "still says it is not collected",
                      lambda eps: collected(eps).update(collection_decision=deepcopy(first(eps, "disabled_api_duplicate")["collection_decision"])))
        contracts = load_json(root / CONTRACTS)
        contracts["contracts"]["silver.new_owner_table"] = {"table_name": "silver.new_owner_table"}
        write_json(root / CONTRACTS, contracts)
        check("(b) new contract owner table", "lakehouse tables")
        shutil.copyfile(ROOT / CONTRACTS, root / CONTRACTS)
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
                          'ALTER TABLE catalog.parcel_identifier RENAME TO unit_official_price;']:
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
        # A lane may fill a table in a service's own schema: the graph names it, and it must exist.
        migration.write_text('CREATE TABLE listing.written_by_people (id integer);\n', encoding="utf-8", newline="")
        check("a service's own table is not a dataset")
        migration.unlink()
        graph = load_json(root / GRAPH)
        next(n for n in graph["nodes"] if n["type"] == "serving_group")["tables"].append("listing.absent")
        try:
            reconcile(root, graph)
        except ValueError as error:
            assert "listing.absent" in str(error), error
        else:
            raise AssertionError("a named service table that no migration makes must be refused")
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
    main()
