"""What each source's data is like now, in words an owner reads: the console's 자료 상태 list and the Slack alarms say the
same names and the same states, from here alone.

The incident sensor (alerts.alarm_on_lane_incidents) judges once a minute whether or not the automation is paused; at
the end of a tick that judged everything it hands its facts to `judge` and writes the answer to the platform database's
one row catalog.data_status, as the role that reads the run-now requests (operator_requests.connect). foundation-api
reads that row and nothing of Dagster. `judged_at` is written by every such tick and the document only when it changed,
so a sensor that stopped shows by its age: the screen then says it could not check, not the last good answer.

Of a source, the first that holds: failed (its collector or a load of its files failed past its retries, or a check of
them did), late (nothing new for longer than its release allows; its daily check did not run; its files wait unread for
a day), paused, unjudged (a sensor that started over and has not read this yet), ok. A lateness that began under the
pause is the pause's. A pause hides no failure. A lane a person rolled back is paused, with that person's reason: the
screen's alone, never an alarm's. A source nothing collects is not_collected, with the catalog's reason.
"""

import datetime
import functools
import hashlib
import json
import os
import re

from foundation_dagster import collect_lane

FAILED, LATE, PAUSED, UNJUDGED, OK, NOT_COLLECTED = "failed", "late", "paused", "unjudged", "ok", "not_collected"
# Worst first: the state of several is the first of these any of them has.
ORDER = (FAILED, LATE, PAUSED, UNJUDGED, OK, NOT_COLLECTED)
WORDS = {FAILED: "실패", LATE: "늦음", PAUSED: "일부러 멈춤", UNJUDGED: "확인 전", OK: "정상", NOT_COLLECTED: "받지 않음"}
COLLECT_FAILED = "자료를 받는 작업이 실패했습니다."
LOAD_FAILED = "받은 자료를 정리하다 실패했습니다."
STEP_FAILED = "화면에 실을 자료를 만들다 실패했습니다."
FILE_REFUSED = "받은 파일에 문제가 있어 넣지 않았습니다."
SILENT = "새 자료가 올 때가 지났는데 오지 않았습니다."
UNCHECKED = "매일 하는 새 자료 확인이 빠졌습니다."
BEHIND = "앞 단계의 새 자료를 하루 넘게 정리하지 못했습니다."
OWN_NAME = "자료 상태 적기"
UNOWNED, NO_LANE = "맡은 작업이 없는 자료", "늦었는지 보는 규칙은 있는데 받거나 만드는 작업을 찾지 못했습니다."
NOT_YET = "아직 확인하지 않았습니다."
RELEASES = {"continuous": "수시", "daily": "매일", "monthly": "매달", "bimonthly": "두 달마다", "quarterly": "석 달마다",
            "yearly": "해마다", "irregular": "정해지지 않음"}
# Where a person sees what the pipeline graph's last nodes serve; a pack of a parcel's section is named by its own title.
SCREENS = {"profile-gateway": "산업단지 화면", "tile-runtime-manifest": "지도", "search-name-index": "검색",
           "serving-real-estate-broker-lookup": "중개사 가입 확인", "serving-unit-official-price": "세대 공시가격"}
# The tables every other one matches its places, parcels and codes with: what they feed is not what a source shows.
MATCHED = ("gold-place-link", "gold-place-id-bridge", "gold-lineage-review-queue", "silver-parcel-lineage",
           "silver-legal-dong-code-change", "silver-legal-dong-code-current", "silver-sigungu-crosswalk")
MATCHING = "주소·지번 맞추기"
PACK = " by-PNU 묶음 파일"
# What the pipeline graph's titles add for its own readers (which table, file or program), no word of an owner's.
GRAPH_WORDS = re.compile(r"\s*(by-PNU 묶음 파일|by-PNU 표|\((판을 쌓는 표|Meilisearch|데이터 API|패널용)\)|서빙본|스냅숏)")
# One lane gathers a thing and another puts it on the screen: the name says which.
DOES = {"run-by-pnu-bake": " 화면에 싣기", "run-gold-versions": " 모으기"}
# The lanes that write no node of the graph, or whose nodes it names in its own words alone.
NAMES = {"gongzzang_member_import": "옛 공짱 회원 옮기기", "gongzzang_listing_import": "옛 공짱 매물 옮기기",
         "industrial_complex_edge_export": "산업단지 화면에 싣기", "map_edit_ledger": "지도에서 고친 기록 모으기",
         "gold_place_id_versions_build": "장소 번호 모으기", "parcel_registry": "필지 번호 모으기",
         "search_name_index_sync": "검색에 싣기", "lineage_stewardship": "바뀐 법정동 코드 모으기",
         "lineage_review_queue": "사람이 볼 필지·주소 목록 만들기",
         "gold_parcel_marker_versions_build": "필지 표시 자리 모으기", "number_without_place": "장소를 못 찾은 번호 모으기"}
LIVE = ("implemented", "partial")
SEOUL = datetime.timezone(datetime.timedelta(hours=9))
BRONZE = "bronze/source="
ENDPOINTS = collect_lane.PLATFORM_ROOT / "contracts" / "public-source-endpoint-catalog.v1.json"
HOST = "FOUNDATION_PLATFORM_OPERATOR_REQUESTS_HOST"


def worst(states):
    return min(states, key=ORDER.index)


def slugs(lane, prefixes):
    """The sources whose Bronze a lane's `write_prefixes` or `read_prefixes` name."""
    return {prefix.removeprefix(BRONZE).strip("/") for prefix in lane.get(prefixes, []) if prefix.startswith(BRONZE)}


@functools.cache
def endpoints():
    return json.loads(ENDPOINTS.read_text(encoding="utf-8"))["endpoints"]


@functools.cache
def made_by():
    """{lane: the titles of what it makes} and {lane: the pipeline graph's nodes it writes}, by the edges its job carries."""
    graph = collect_lane.pipeline_graph()
    ends, titles = {edge["id"]: edge["to"] for edge in graph["edges"]}, {node["id"]: node["title"] for node in graph["nodes"]}
    nodes = {entry["id"]: list(dict.fromkeys(ends[edge] for edge in entry.get("pipeline_graph_edges", []) if edge in ends))
             for entry in collect_lane.all_jobs(collect_lane.jobs())}
    return {lane: [titles[node] for node in made] for lane, made in nodes.items()}, nodes


@functools.cache
def screens():
    """{source: the screens its data reaches}, by the pipeline graph's live edges."""
    graph = collect_lane.pipeline_graph()
    nodes, following = {node["id"]: node for node in graph["nodes"]}, {}
    for edge in graph["edges"]:
        if edge["status"] in LIVE and nodes[edge["to"]]["type"] != "source_group":
            following.setdefault(edge["from"], []).append(edge)
    groups = {node.get("endpoint_catalog_group"): node["id"] for node in graph["nodes"] if node["type"] == "source_group"}
    found = {}
    for endpoint in endpoints():
        slug = endpoint["bronze"]["source_slug"]
        ahead = [edge["to"] for edge in following.get(groups.get(endpoint["group"]), [])
                 if slug in edge.get("source_slugs", [slug])]
        reached = set()
        while ahead:
            node = ahead.pop()
            if node not in reached:
                reached.add(node)
                ahead += [edge["to"] for edge in following.get(node, []) if node not in MATCHED]
        shown = {SCREENS.get(node) or nodes[node]["title"].removesuffix(PACK) for node in reached
                 if node in SCREENS or nodes[node]["title"].endswith(PACK)}
        found[slug] = sorted(shown) or ([MATCHING] if reached & {*MATCHED[3:]} else [])
    return found


def title(name):
    """A lane's name in the owner's words: the sources it collects, else what it makes and whether it gathers it or puts it
    on the screen, else its id."""
    if name in NAMES:
        return NAMES[name]
    lane = collect_lane.contract()["collect"]["lanes"].get(name, {})
    wrote = slugs(lane, "write_prefixes")
    names = [each["display_name_ko"] for each in endpoints() if each["bronze"]["source_slug"] in wrote]
    names = list(dict.fromkeys(names)) or [GRAPH_WORDS.sub("", each) + DOES.get(lane.get("command"), "")
                                           for each in dict.fromkeys(made_by()[0].get(name, []))]
    return name if not names else names[0] + (f" 외 {len(names) - 1}가지" if len(names) > 1 else "")


def day(text):
    return datetime.datetime.combine(datetime.date.fromisoformat(text), datetime.time(), SEOUL)


def said(text):
    date = datetime.date.fromisoformat(text)
    return f"{date.month}월 {date.day}일"


def pause(platform):
    """(when it began, the sentence) of the contract's pause, or None."""
    automation = platform["dagster"]["automation"]
    if not automation["paused"]:
        return None
    return (day(automation["paused_from"]).timestamp(),
            f"{said(automation['paused_from'])}부터 멈춰 두었습니다. 다시 켤 날은 아직 정하지 않았습니다.")


def of_the_pause(lane, since, paused):
    """Whether contract lane `lane` is late since `since` only because of the pause. What keeps the platform itself does
    not wait with the data (instigators.lane_status)."""
    return paused is not None and not lane.get("management") and since >= paused[0]


def lane_states(facts, lanes, paused):
    """{lane: (state, why)}. `facts`: `failed` {lane: run id}, `check_failed` {check: lane}, `stale` {lane: since},
    `behind` {lane: since, of those a day behind}, `held` {lane: why a rollback holds it, a person's words}, `unread` the loads not judged yet."""
    states = {}
    for name, lane in lanes.items():
        load = bool(slugs(lane, "read_prefixes")) and collect_lane.started_by_inputs(lane)
        why = COLLECT_FAILED if slugs(lane, "write_prefixes") else LOAD_FAILED if load else STEP_FAILED
        late = [(facts["stale"].get(name), UNCHECKED), (facts["behind"].get(name), BEHIND)]
        late = [text for since, text in late if since is not None and not of_the_pause(lane, since, paused)]
        if name in facts["failed"] or name in facts["check_failed"].values():
            states[name] = FAILED, why
        elif name in facts["held"]:
            states[name] = PAUSED, facts["held"][name]
        elif late:
            states[name] = LATE, late[0]
        elif paused is not None and not lane.get("management"):
            states[name] = PAUSED, paused[1]
        elif lane.get("paused"):
            states[name] = PAUSED, "멈춰 두었습니다."
        elif name in facts["unread"]:
            states[name] = UNJUDGED, NOT_YET
        else:
            states[name] = OK, ""
    return states


def refused(facts, name):
    """The files the lane's newest failed run left out by name, when that is all its failure was; else None."""
    found = [names for check, (run, names) in facts["named"].items()
             if facts["check_failed"].get(check) == name and facts["failed"].get(name, run) == run]
    return {each for names in found for each in names} or None


def judge(facts, platform, catalog=None):
    """{"paused": the pause's sentence or None, "sources": {slug: name, cadence, screens, newest_at, as_of, state, why, lane}, "steps": the lanes past the sources'
    own that failed, are late or that a rollback holds, and what a rule holds and no lane makes, "datasets": {pipeline graph node: state}} from one tick's `facts` (lane_states, `named`
    {check: (run id, names)}, `unowned` the assets of a rule and no lane, `silent`, the sources past their release, and `delivered` {slug: newest_at, as_of},
    as the last read of the Bronze ledger found them, source_delivery.py)."""
    lanes, paused = platform["collect"]["lanes"], pause(platform)
    states = lane_states(facts, lanes, paused)
    writers, readers = {}, {}
    for name, lane in lanes.items():
        for slug in slugs(lane, "write_prefixes"):
            writers[slug] = name
        if collect_lane.started_by_inputs(lane):
            for slug in slugs(lane, "read_prefixes"):
                readers.setdefault(slug, []).append(name)
    sources = {}
    for endpoint in catalog or endpoints():
        slug, cadence = endpoint["bronze"]["source_slug"], endpoint.get("expected_cadence")
        about = {"name": endpoint["display_name_ko"], "cadence": RELEASES[cadence["release"]] if cadence else None,
                 "screens": screens().get(slug, []), **facts["delivered"].get(slug, {})}
        if cadence is None or slug not in writers:
            why = (endpoint.get("collection_decision") or {}).get("reason_ko") or (cadence or {}).get("basis_ko", "")
            sources.setdefault(slug, {**about, "state": NOT_COLLECTED, "why": why, "lane": None})
            continue
        found = []
        for name in [writers[slug], *readers.get(slug, [])]:
            state, why = states[name]
            files = refused(facts, name) if state == FAILED else None
            if files is not None:
                state, why = (FAILED, FILE_REFUSED) if any(slug.endswith(f"__{each}") or slug == each for each in files) \
                    else (PAUSED, paused[1]) if paused else (OK, "")
            found.append((state, why, name))
        if slug in facts["silent"]:
            found.append((LATE, SILENT, writers[slug]))
        state, why, name = min(found, key=lambda each: ORDER.index(each[0]))
        sources[slug] = {**about, "state": state, "why": why, "lane": name}
    shown = set(writers.values()) | {name for names in readers.values() for name in names}
    steps = [{"name": title(name), "state": state, "why": why, "lane": name}
             for name, (state, why) in sorted(states.items()) if name not in shown and (state in (FAILED, LATE) or name in facts["held"])]
    steps += [{"name": UNOWNED, "state": UNJUDGED, "why": NO_LANE, "lane": asset} for asset in sorted(facts["unowned"])]
    datasets = {}
    for name, nodes in made_by()[1].items():
        for node in nodes if name in states else []:
            datasets[node] = worst([datasets.get(node, NOT_COLLECTED), states[name][0]])
    return {"paused": paused[1] if paused else None, "sources": sources, "steps": steps, "datasets": datasets}


def read(connect):
    """The document last written, None before the first."""
    connection = connect()
    try:
        with connection.cursor() as cursor:
            cursor.execute("SELECT document FROM catalog.data_status")
            row = cursor.fetchone()
    finally:
        connection.close()
    return row and row[0]


def write(document, state, connect):
    """The tick's answer into the platform database: when it was judged, and the document when it changed. Outside AWS
    (no database named) nothing."""
    if not os.environ.get(HOST):
        return
    text = json.dumps(document, ensure_ascii=False, sort_keys=True)
    digest = hashlib.sha256(text.encode()).hexdigest()
    connection = connect()
    try:
        with connection, connection.cursor() as row:
            if state.get("written") == digest:
                row.execute("UPDATE catalog.data_status SET judged_at = now()")
            if state.get("written") != digest or not row.rowcount:
                row.execute("INSERT INTO catalog.data_status (judged_at, document) VALUES (now(), %s) ON CONFLICT (singleton) "
                            "DO UPDATE SET judged_at = excluded.judged_at, document = excluded.document", (text,))
    finally:
        connection.close()
    state["written"] = digest
