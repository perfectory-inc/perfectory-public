"""Only the credential vendor reads the minting token, a lane's run reaches only its own lane, and a source key is
read only by the lanes that name it (contract collect.source_secrets).

infra/aws/collect.tf as the parser reads the stack (aws_stack.py), and the contract's lanes: only the vendor's
blocks name the token and its slot refuses every other reader; neither a lane's run role nor Dagster's roles can
read it; a lane role may invoke its own alias, read the database role's secret and its own source keys, nothing
else, and sits under the contract's run path, the only one Dagster may pass; no block names a lane (a lane is
data); and each lane's scope is its own: Bronze and media prefixes no other lane writes, its state prefix
generated from its id, no table (the table half waits).
"""

import hashlib
import json
import pathlib
import re
import unittest

import aws_stack
from aws_stack import body, naming, references, statements

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
from foundation_dagster import collect_lane  # noqa: E402
TOKEN = "aws_secretsmanager_secret.r2_mint_token"
VENDOR = ["aws_lambda_function.r2_vend", "aws_secretsmanager_secret_policy.r2_mint_token",
          "data.aws_iam_policy_document.r2_vend"]
BRONZE = re.compile(r"^bronze/source=[a-z0-9]+__[a-z0-9_]+/$")
# The content-addressed media forms (config/naming.contract.json areas.media.forms): the prefixes a collector stores into.
MEDIA_FORMS = json.loads((PLATFORM / "config" / "naming.contract.json").read_text(encoding="utf-8"))["areas"]["media"]["forms"]
# A customer's listing photos are the listing service's, never a collector's.
MEDIA = tuple(sorted(form.split("sha256/")[0] for name, form in MEDIA_FORMS.items()
                     if "/sha256/" in form and name != "listing_photo"))
LISTING_PHOTOS = MEDIA_FORMS["listing_photo"].split("{sha256}")[0]


def handoff_prefixes():
    """{Silver table: its load's handoff prefix} from the source contracts that declare one (the export writes each
    object's converted handoff there and the load reads it where it is)."""
    found = {}
    for path in sorted([*(PLATFORM / "contracts" / "lakehouse").glob("*-source-objects.json"),
                        *(PLATFORM / "datasets").rglob("*-source-objects.json")]):
        document = json.loads(path.read_text(encoding="utf-8"))
        table = (document.get("silver_refresh") or {}).get("table")
        if table and document.get("handoff_prefix"):
            found[table] = document["handoff_prefix"] + "/"
    # The HUB family lanes' source contracts are derived in Rust (lakehouse-domain hub_lane_family.rs source_document).
    for path in sorted((PLATFORM / "contracts" / "lakehouse").glob("hub-lane-family-*.v1.json")):
        for lane in json.loads(path.read_text(encoding="utf-8"))["lanes"]:
            found["silver." + lane.replace("-", "_")] = "work/hubgokr__" + lane.replace("-", "_") + "/"
    return found


def lanes():
    """The contract's lanes, each with its job's started_by (SSOT item 5: said by its definition only) and its generated
    prefixes (SSOT item 35: a Silver refresh lane's are its source contract's)."""
    listed = json.loads((PLATFORM / "orchestration" / "jobs.v1.json").read_text(encoding="utf-8"))
    started = {job["id"]: job.get("started_by") for job in listed["aws_jobs"]}
    prefixes = json.loads((PLATFORM / "config" / "collect-lane-prefixes.v1.json").read_text(encoding="utf-8"))["lanes"]
    return {name: {**lane, **prefixes[name], **({"started_by": started[name]} if started.get(name) else {})}
            for name, lane in aws_stack.contract()["collect"]["lanes"].items()}


class OnlyTheVendorReadsTheToken(unittest.TestCase):
    def test_the_vendor_reads_the_minting_token_only(self) -> None:
        reads = [statement for statement in statements("data.aws_iam_policy_document.r2_vend").values()
                 if "secretsmanager:GetSecretValue" in statement["actions"]]
        self.assertEqual([statement["resources"] for statement in reads], [[f"${{{TOKEN}.arn}}"]])

    def test_only_the_vendor_s_blocks_name_the_token(self) -> None:
        self.assertEqual(sorted(naming(TOKEN)), VENDOR)

    def test_the_token_s_slot_refuses_every_reader_but_the_vendor(self) -> None:
        deny = statements("data.aws_iam_policy_document.r2_mint_token")["OnlyTheVendorReads"]
        self.assertEqual((deny["effect"], deny["actions"]), ("Deny", ["secretsmanager:GetSecretValue"]))
        self.assertEqual(deny["condition"][0]["values"], ["${aws_iam_role.r2_vend.arn}"])
        self.assertEqual(deny["condition"][0]["test"], "ArnNotEquals")

    def test_neither_a_lane_s_run_role_nor_dagster_s_roles_can_read_the_token(self) -> None:
        for role in ("lane", "dagster", "dagster_execution", "run_execution"):
            named = references(body(f"data.aws_iam_policy_document.{role}"))
            self.assertFalse([name for name in named if name.startswith(TOKEN)], f"the {role} role reads {TOKEN}")

    def test_no_catalog_token_the_table_half_is_not_here(self) -> None:
        self.assertNotIn("r2_catalog_reader_token", json.dumps(aws_stack.stack()))
        self.assertFalse((PLATFORM / "infra" / "aws" / "r2-vend" / "iceberg_catalog.py").exists())


class ALaneRoleReachesOnlyItsOwn(unittest.TestCase):
    def test_a_lane_role_asks_only_its_own_alias_and_reads_the_database_role_and_its_source_keys(self) -> None:
        lane = statements("data.aws_iam_policy_document.lane")
        self.assertEqual({sid: (statement["actions"], statement["resources"]) for sid, statement in lane.items()}, {
            "AskTheVendorForThisLane": (["lambda:InvokeFunction"], ["${aws_lambda_alias.lane[each.key].arn}"]),
            "ReadTheDatabaseRole": (["secretsmanager:GetSecretValue"], ["${local.lane_database_secret[each.key]}"]),
        })
        dynamic = body("data.aws_iam_policy_document.lane")["dynamic"]["statement"][0]
        self.assertIn("each.value.secrets", references(dynamic["for_each"]))
        content = dynamic["content"][0]
        self.assertEqual((content["sid"], content["actions"]), ("ReadItsSourceKeys", ["secretsmanager:GetSecretValue"]))
        self.assertIn("aws_secretsmanager_secret.source", references(content["resources"]))
        self.assertIn("statement.value", references(content["resources"]))
        self.assertNotIn("aws_lambda_function.r2_vend.arn", references(body("data.aws_iam_policy_document.lane")),
                         "the unqualified function would serve any lane")

    def test_at_glue_a_lane_moves_the_tables_it_writes_and_makes_or_takes_away_none(self) -> None:
        document = body("data.aws_iam_policy_document.lane_tables")
        self.assertEqual({sid: statement["actions"] for sid, statement in statements("data.aws_iam_policy_document.lane_tables").items()},
                         {"ReadWhatItSelects": ["glue:GetCatalog", "glue:GetDatabase", "glue:GetTable"], "ReadTheTablesFiles": ["s3:GetObject"]})
        # Those of a lane that writes a table.
        [moves] = document["dynamic"]["statement"]
        [content] = moves["content"]
        self.assertEqual((content["sid"], content["actions"]), ("MoveWhatItWrites", ["glue:GetTable", "glue:UpdateTable"]))
        self.assertIn("statement.value", references(content["resources"]))
        self.assertIn("local.lane_changes_named", references(moves["for_each"]))
        [files] = statements("data.aws_iam_policy_document.lane_files").values()
        self.assertEqual((files["sid"], files["actions"]), ("AddFilesToItsOwn", ["s3:AbortMultipartUpload", "s3:PutObject"]))
        self.assertIn("local.lane_folders", references(body("data.aws_iam_policy_document.lane_files")["for_each"]))
        # Every lane's are the declaration's word, as at the Lakekeeper catalog.
        self.assertEqual(references(document["for_each"]), ["local.lakekeeper_lanes"])
        rights = {right for grants in collect_lane.lakekeeper_declaration()["lanes"].values() for right in grants}
        spoken = str(document) + str(body("local.lane_changes"))
        self.assertEqual({right for right in rights if f".{right}, []" not in spoken}, set(), "a right no role is given")

    def test_both_roles_a_lane_has_take_its_own_tables_rights(self) -> None:
        self.assertEqual(body("aws_iam_policy.lane_tables")["for_each"], "${data.aws_iam_policy_document.lane_tables}")
        for role, attachment in (("lane", "lane_tables"), ("task_lane", "task_lane_tables")):
            taken = body(f"data.aws_iam_policy_document.{role}")["source_policy_documents"]
            self.assertIn("data.aws_iam_policy_document.lane_work", references(taken))
            self.assertIn("data.aws_iam_policy_document.lane_files", references(taken))
            self.assertIn("if id == each.key", taken)
            given = body(f"aws_iam_role_policy_attachment.{attachment}")
            self.assertIn(f"aws_iam_role.{role}", str(given["role"]) + str(given["for_each"]))
            self.assertIn(given["policy_arn"], ("${each.value.arn}", "${aws_iam_policy.lane_tables[each.key].arn}"))

    def test_a_folder_of_an_older_name_is_a_declared_table_s(self) -> None:
        declared = {table.removesuffix("__current") for table in collect_lane.lakekeeper_declaration()["tables"]}
        self.assertLessEqual(set(aws_stack.contract()["lakehouse"]["folders"]), declared)

    def test_a_lane_reads_one_database_role_the_runtime_s_unless_the_contract_names_its_own(self) -> None:
        # W135: the tile lanes connect as the publisher, which alone may write the
        # publication revisions, and so do the map-edit folds, which read the publication ledger for the
        # release each edit was saved over; those that write listings or members' tables each as its own; every other
        # lane as the runtime role. The choice is the contract's lane `database`.
        local = aws_stack.stack()["locals"]
        self.assertIn('local.lane_database_secrets[try(lane.database, "runtime")]', local["lane_database_secret"])
        self.assertEqual({role: re.search(r"aws_secretsmanager_secret\.foundation_(\w+)\.arn", secret).group(1)
                          for role, secret in local["lane_database_secrets"].items()},
                         {role: role for role in ("runtime", "publisher", "listing_import", "broker_roster")})
        lanes = json.loads((PLATFORM / "config" / "aws-platform.contract.json").read_text(encoding="utf-8"))["collect"]["lanes"]
        self.assertEqual({job_id: lane["database"] for job_id, lane in lanes.items()
                          if lane.get("database", "publisher") != "publisher"},
                         {"gongzzang_listing_import": "listing_import", "gongzzang_member_import": "listing_import",
                          "real_estate_broker_lookup_load": "broker_roster"})
        self.assertEqual({job_id for job_id, lane in lanes.items() if lane.get("database") == "publisher"},
                         {job_id for job_id, lane in lanes.items() if "tiles" in lane or (
                             lane["command"] == "run-map-edit-fold" and lane["environment"]["STEP"] == "ledger")})

    def test_a_source_key_s_slot_refuses_every_reader_but_the_lanes_that_name_it(self) -> None:
        deny = body("data.aws_iam_policy_document.source_secret")["statement"][0]
        self.assertEqual((deny["sid"], deny["effect"]), ("OnlyItsLanesRead", "Deny"))
        self.assertIn("aws_iam_role.lane", references(deny["condition"][0]["values"]))
        self.assertIn("each.value.lanes", references(deny["condition"][0]["values"]))
        self.assertEqual(body("aws_secretsmanager_secret_policy.source")["block_public_policy"], True)

    def test_lane_roles_sit_under_the_contract_s_run_path(self) -> None:
        self.assertEqual(body("aws_iam_role.lane")["path"], "${local.contract.ecs.run_role_path}")
        self.assertEqual(body("aws_iam_role.lane")["for_each"], "${local.collect.lanes}")

    def test_a_lane_role_name_fits_iam_s_64(self) -> None:
        # Incident: B2's plan refused perfectory-platform-silver-building-maintenance-regular-inspection-history (74).
        self.assertEqual(body("aws_iam_role.lane")["name"], "${local.project}-${local.lane_role_suffix[each.key]}")
        platform = aws_stack.contract()
        names = {id: collect_lane.lane_role_name(platform, lane) for id, lane in lanes().items()}
        self.assertFalse({id: name for id, name in names.items() if len(name) > 64})
        self.assertEqual(len(set(names.values())), len(names), "two lanes share a run role")
        long = {"role": "silver-" + "x" * 60}
        full = f"{platform['tags']['project']}-{long['role']}"
        self.assertEqual(collect_lane.lane_role_name(platform, long),
                         full[:55] + "-" + hashlib.sha256(full.encode()).hexdigest()[:8])

    def test_a_lane_is_data_no_block_names_one(self) -> None:
        stack = json.dumps(aws_stack.stack())
        for lane in lanes():
            self.assertNotIn(lane, stack)

    def test_the_state_prefix_is_generated_from_the_lane_s_id(self) -> None:
        self.assertIn("local.collect.state_prefix", references(body("local.lane_writes")))
        self.assertIn("local.lane_writes[id]", " ".join(body("local.vendor_lanes").split()))
        for name, lane in lanes().items():
            for prefix in lane["write_prefixes"]:
                self.assertFalse(prefix.startswith(aws_stack.contract()["collect"]["state_prefix"]),
                                 f"{name} declares a state prefix: it is generated")


def serving_root(gateway: str) -> str:
    """The object root of a serving gateway the R2 connection contract declares, as a write prefix."""
    contract = json.loads((PLATFORM / "config" / "r2-connections.contract.json").read_text(encoding="utf-8"))
    return contract[gateway]["object_key"]["root"] + "/"


def complex_index_prefix() -> str:
    """The folder of the industrial-complex index and its history, as a write prefix."""
    contract = json.loads((PLATFORM / "config" / "r2-connections.contract.json").read_text(encoding="utf-8"))
    return contract["industrial_complex_documents"]["index_history_dir"] + "/"


def bake_prefixes(lane: str) -> set[str]:
    """What a by-PNU bake lane writes. A kind lane: its host's object root's folder, then its kind,
    which holds its by-pnu and packs folders. A lane with a gateway block of its own (the parcel and building lanes,
    the unit price line): its object root and its packs root, not their shared folder, which holds the
    kind lanes too (W129)."""
    contract = json.loads((PLATFORM / "config" / "r2-connections.contract.json").read_text(encoding="utf-8"))
    line = contract.get("by_pnu_lanes", {}).get(lane) or contract[f"{lane}_by_pnu_gateway"]
    if "host" in line:
        root = contract[line["host"]]["object_key"]["root"]
        return {f"{root.rsplit('/', 1)[0]}/{line['kind']}/"}
    return {line["object_key"]["root"] + "/", line["section_packs"]["root"] + "/"}


def followed_reads(lane: str) -> set[str]:
    """What a by-PNU bake lane reads of another: the by-pnu folder of the lane its documents follow, whose served state
    its gate reads (documents_follow_lane; W129)."""
    contract = json.loads((PLATFORM / "config" / "r2-connections.contract.json").read_text(encoding="utf-8"))
    followed = contract.get("by_pnu_lanes", {}).get(lane, {}).get("documents_follow_lane")
    if not followed:
        return set()
    line = contract.get("by_pnu_lanes", {}).get(followed) or contract[f"{followed}_by_pnu_gateway"]
    return {line["object_key"]["root"] + "/"}


# The one file that names the lists of the edition in service, moved with If-Match by every lane that writes files of it,
# and the land documents, whose sections those lanes write.
EDITION = "serving/edition.json"
LAND_DOCUMENTS = "serving/parcel/"


def dataset_folders() -> set[str]:
    """The folders of the datasets an edition names, as the code that writes and reads them does."""
    source = (PLATFORM / "crates/technical/foundation-serving-files/src/datasets.rs").read_text(encoding="utf-8")
    return {f"serving/{name}/" for name in re.findall(r'^pub const \w+: &str = "([a-z-]+)";$', source, re.M)}


def serving_edition_scope() -> tuple[str, set[str]]:
    """The edition file the lane that switches the edition writes, and what it reads to: every by-PNU lane's lists."""
    contract = json.loads((PLATFORM / "config" / "r2-connections.contract.json").read_text(encoding="utf-8"))
    bakes = [lane["environment"]["LANE"] for lane in lanes().values() if lane["command"] == "run-by-pnu-bake"]
    lists = {prefix for lane in bakes for prefix in bake_prefixes(lane) if not prefix.endswith("/packs/")}
    parcels = contract["parcel_by_pnu_gateway"]["object_key"]["root"].rsplit("/", 1)[0] + "/"
    return contract["serving_edition"]["object_key"], {parcels} | {each for each in lists if not each.startswith(parcels)}


class EachLaneHasItsOwnScope(unittest.TestCase):
    def test_every_lane_is_a_collector_or_a_load_of_the_job_list(self) -> None:
        jobs = {job["id"]: job for job in json.loads((PLATFORM / "orchestration" / "jobs.v1.json").read_text(encoding="utf-8"))["aws_jobs"]}
        for name, lane in lanes().items():
            if lane["handover"] == "none":
                continue
            # A load (`started_by: inputs`, W109e) is a Silver or Gold job; every other lane collects.
            group = ("silver", "gold") if lane.get("started_by") == "inputs" else ("collect",)
            self.assertIn(jobs[name]["dagster_group"], group, name)

    def test_a_lane_writes_bronze_and_media_only_and_names_no_table(self) -> None:
        # A lane reaches a table only through the Lakekeeper catalog, with the grants generated from the graph
        # (config/lakekeeper-declaration.v1.json); its object scope never names one. The
        # parcel source contract's accepted editions are written by the one lane that contract names (W101c,
        # coordinator 2026-12-02: an edition accepted by the contract's rule, no pull request). A Silver refresh load
        # writes and reads the handoff prefix its table's source contract declares, that one only (coordinator
        # 2026-12-03, W121d option a: derived from the contract, never listed here).
        handoffs = handoff_prefixes()
        declaration = json.loads((PLATFORM / "config" / "lakekeeper-declaration.v1.json").read_text(encoding="utf-8"))
        parcel = json.loads((PLATFORM / "datasets/silver/parcel-boundary/vworld-parcel-source-objects.json")
                            .read_text(encoding="utf-8"))["accepted_editions"]
        for name, lane in lanes().items():
            # A load lane may write tables only (W121: the lineage stewardship lane), and so may a beat lane the catalog
            # grants a table to write (W135: the map-edit folds append to their ledger); a collector writes objects.
            if lane.get("started_by") != "inputs" and not declaration["lanes"].get(name, {}).get("write"):
                self.assertTrue(lane["write_prefixes"], f"{name} has no write prefix")
            accepts = {parcel["prefix"]} if name == parcel["writer_lane"] else set()
            owned = ({handoffs[table] for table in declaration["lanes"].get(name, {}).get("write", []) if table in handoffs}
                     if lane["command"] == "run-silver-refresh" else set())
            # A by-PNU bake writes its kind's serving objects only (W129): the host's roots with the kind
            # inserted, `serving/parcels/<kind>/` beside `.../by-pnu` and `.../packs`.
            reads = set()
            if lane["command"] == "run-by-pnu-bake":
                owned |= bake_prefixes(lane["environment"]["LANE"])
                reads = followed_reads(lane["environment"]["LANE"])
                if name == aws_stack.contract()["collect"]["serving_edition_lane"]:
                    edition, reads = serving_edition_scope()
                    owned |= {edition}
                    self.assertIn(edition, lane["write_prefixes"])
                    self.assertEqual(set(lane["read_prefixes"]), reads)
            # A versions build keeps its spool for a restart in its own work store folder, named by its build
            # (W129, kind_versions_spool_store).
            if lane["command"] == "run-gold-versions":
                owned |= {f"work/{lane['environment']['BUILD']}/"}
            # The files its own task brings wait in the lane's work store folder until the lane lands them.
            if "task" in lane.get("files", {}):
                owned |= {lane["environment"]["AGENT_PREFIX"]}
            # The industrial-complex profile export writes the profile gateway's objects and the complex index with its
            # history only (W129; W134 2026-12-10: without the index folder every run's HEAD of the index was 403).
            if lane["command"] == "export-industrial-complex-gold-profiles":
                owned |= {serving_root("profile_gateway"), complex_index_prefix()}
            # The old Gongzzang's listing photos are customers' photos: the one-off imports store them where a confirmed
            # upload lands, the listing photo form's content-keyed head.
            if lane["command"] in ("import-gongzzang-listings", "import-gongzzang-members"):
                owned |= {LISTING_PHOTOS}
            # A lane that writes files of the edition writes them under their datasets, and the one file that names them.
            if EDITION in lane["write_prefixes"]:
                owned |= {EDITION} | dataset_folders()
            # The closing lane writes what was decided and the one file every door reads what is closed from.
            if lane["command"] == "close-public":
                connections = json.loads((PLATFORM / "config" / "r2-connections.contract.json").read_text(encoding="utf-8"))
                owned |= {connections["public_closing"]["object_key"]}
                self.assertEqual(set(lane["write_prefixes"]), owned | {"bronze/source=perfectory__public_closing/"})
            for prefix in lane["write_prefixes"]:
                self.assertTrue(BRONZE.match(prefix) or prefix in MEDIA or prefix in accepts
                                or prefix in owned, f"{name}: {prefix}")
            self.assertNotIn("read_tables", lane, f"{name}: a lane's tables are its catalog grants")
            # Every reader of the parcel source contract lays the accepted editions over it (W121).
            for prefix in lane.get("read_prefixes", []):
                # The customer photo copy reads the confirmed listing photos.
                self.assertTrue(BRONZE.match(prefix) or prefix == parcel["prefix"] or prefix in owned or prefix in reads
                                # The notices' reader and the check of the sales' papers open the stored files.
                                or (prefix == MEDIA_FORMS["received"].split("{sha256}")[0]
                                    and name in ("complex_document_facts", "media_paper_check"))
                                or (prefix == MEDIA_FORMS["display"].split("{sha256}")[0] and name == "media_paper_check")
                                or (prefix == LISTING_PHOTOS
                                    and name == aws_stack.contract()["customer_photos"]["lane"]),
                                f"{name} reads {prefix}")
        self.assertIn(parcel["prefix"], lanes()[parcel["writer_lane"]]["write_prefixes"])

    def test_the_lane_that_puts_an_edition_in_service_reads_all_that_is_written_of_it(self) -> None:
        # It reads the list of every dataset, and comes after the lanes that write them (collect_lane.producers).
        written = {prefix for lane in lanes().values() if EDITION in lane["write_prefixes"]
                   for prefix in lane["write_prefixes"]} & dataset_folders()
        self.assertTrue(written)
        self.assertEqual(set(lanes()["serving_edition_switch"]["read_prefixes"]), written)

    def test_no_two_lanes_write_the_same_bronze_prefix(self) -> None:
        seen = {}
        for name, lane in lanes().items():
            for prefix in lane["write_prefixes"]:
                # A photo is keyed by its content: two that store one store the same bytes.
                if prefix in (*MEDIA, LISTING_PHOTOS, EDITION, LAND_DOCUMENTS):
                    continue
                self.assertNotIn(prefix, seen, f"{name} and {seen.get(prefix)}")
                seen[prefix] = name

    def test_only_the_court_auction_lane_reaches_court_auction(self) -> None:
        # The court auction collector moved with its component's switch (root PR-B, W121; W101c 2026-12-02) and its
        # host copy left with the host (W136, 2026-12-15): the lane is the one copy (handover none), its owed work
        # read from the lines it landed itself (state ledger, collect.seen).
        for name, lane in lanes().items():
            scopes = [*lane["write_prefixes"], *lane.get("read_prefixes", [])]
            if name == "court_auction_collect":
                self.assertEqual((lane["handover"], lane["state"]), ("none", "ledger"))
                self.assertTrue(all(scope.startswith(("bronze/source=courtauctiongokr__", "media/")) for scope in scopes))
                # The collector stores photos and their sources, and the sale specifications as documents
                # (crates/collect, sources/court_auction/specifications.rs): every form (2026-12-07: six runs failed on the first PDF).
                self.assertEqual(sorted(p for p in lane["write_prefixes"] if p.startswith("media/")), list(MEDIA))
                continue
            if name == "court_auction_silver":
                # Its load only reads what the collector wrote.
                self.assertEqual(lane["write_prefixes"], [])
                self.assertTrue(all(scope.startswith("bronze/source=courtauctiongokr__") for scope in scopes))
                continue
            for scope in scopes:
                self.assertNotIn("courtauction", scope.replace("_", ""), name)

    def test_a_source_key_is_declared_once_and_named_by_a_lane(self) -> None:
        declared = aws_stack.contract()["collect"]["source_secrets"]
        # W135: an observed source's token is the code server's (its sensor reads the store's head), no lane's.
        observed = {entry["token_secret"] for entry in aws_stack.contract()["collect"].get("observed_sources", {}).values()
                    if "token_secret" in entry}
        # W130c: the staff task's own map-edit writer token (contract staff.map_edit_write_slot) is its own, no lane's.
        staff = {name for name, slot in declared.items() if slot == aws_stack.contract()["staff"]["map_edit_write_slot"]}
        # W139b: a Worker's load-test token is the load task's (contract checks.load.load_tokens), no lane's.
        load = set(aws_stack.contract()["checks"]["load"].get("load_tokens", {}).values())
        # A business owner's claim: the member API's own read of the tax office's key (contract member_api).
        member = {aws_stack.contract()["member_api"]["business_registry_key"]}
        named = {name for lane in lanes().values() for name in lane["secrets"]} | observed | staff | load | member
        self.assertEqual(named, set(declared), "a key no lane reads, or a lane reading an undeclared key")


if __name__ == "__main__":
    unittest.main()
