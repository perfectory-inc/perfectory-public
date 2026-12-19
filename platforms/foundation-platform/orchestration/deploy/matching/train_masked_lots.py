"""The masked-lot models' training (root ADR-0662 §5): Splink fits each dataset's m and u over the pairs the scoring
compares, and the bands of the posterior are measured on the half it did not train on.

Input: the directory `export-scoring-pairs` wrote for one 시도 (pairs.parquet: every masked deal and candidate the
scoring compares, both sides' columns; masked.parquet; titles.parquet; sub_parcels.parquet; place_inference.json, the
contract's `place_inference` the pairs were made under). The comparisons (their levels' SQL) are the contract's: the training re-fits their m and u only, so
the levels a model is trained on are the levels Rust scores with, and a change of levels is a contract change.

Truths, never the evidence they label:
- a building dataset: the one single parcel of the deal's block whose main building title matches the deal's
  사용승인 year and 연면적 and whose zone fits (`truth`), judged right when the candidate holds it or lies within its
  register's site (main parcel and 부속지번); that truth reads the titles the building comparisons weigh, so the land
  comparisons are fitted on it and the building comparisons on the land unique fit (area exact, zone, 지목 and a sale
  0..120 days after, `truth_fit`);
- 토지: two views label each other (the area·zone·지목 unique fit labels the owner comparison, the sale unique fit the
  others).
A band is measured when its two truths agree (their Wilson intervals overlap) or both reach the contract's
precision_bar at their Wilson low; its precision is then the truth's of the lower low, else it is unmeasured
(`band_of`, root ADR-0662 addendum: one rule, every dataset).

The nation is trained a 시도 at a time, in two passes, each 시도 its own task (orchestration/foundation_dagster/matching.py):
- `fit`: Splink fits the 시도's m and u (`fit`); a dataset's national m and u are the 시도's, each weighted by what it
  was fitted on (`combined`: a comparison's m by its labels, u by the random pairs the 시도's deals and candidates make,
  so the national u is the chance of a level in a random pair of one 시도);
- `measure`: the 시도's posterior under those national weights, and each band's right and judged per truth (`measure`).
  A deal's posterior is normalised over its own candidates, all of one 시도, so the national bands are the 시도's counts
  summed (`summed`), then `band_of`: the bands measured are the model shipped.
Run as the matching task's second container (Dagster Pipes; the export directory, DuckDB's memory and, to measure,
the national weights in the session's extras), it reports one materialization of the 시도's fits or counts. Without
Pipes, `python train_masked_lots.py <export dir> <out dir>` runs both passes over one export and writes
<out dir>/<dataset>.{model,buckets}.json, the shadow runs' form.
"""

import hashlib
import json
import math
import os
import sys
import tempfile
import time

BANDS = [(0.999, 1.01), (0.995, 0.999), (0.99, 0.995), (0.95, 0.99), (0.9, 0.95), (0.5, 0.9), (0.2, 0.5), (0.05, 0.2)]
# The train half: a deal's row key hashed (the shadow runs' split, so their measurements compare).
TRAIN = "hash(split_part(row_id, '|', 3)) % 2 = 0"
DEAL_COLUMNS = {"area": "area_l", "zone": "zone_l", "jimok": "jimok_l", "deal_date": "deal_date_l",
                "building_year": "building_year_l", "floor_area": "floor_area_l"}
CANDIDATE_COLUMNS = ("area", "zone", "jimok", "sold_on", "owner_file_end", "years", "floors", "floor_sum")
LAND = "real_transaction_land_trade"
BUILDING = ("byear", "floor")


def wilson(right, judged, z=1.96, side=-1):
    """The 95% Wilson low end of right/judged (the high end with side=1), None for nothing judged."""
    if judged == 0:
        return None
    p = right / judged
    d = 1 + z * z / judged
    c = p + z * z / (2 * judged)
    a = z * math.sqrt(p * (1 - p) / judged + z * z / (4 * judged * judged))
    return round((c + side * a) / d, 4)


def band_of(per_truth, bar):
    """A band's (precision, Wilson low): measured when its two truths agree (Wilson intervals overlap) or both reach
    bar at their Wilson low, the truth's of the lower low; (None, None) unmeasured, as when a truth judged nothing."""
    if len(per_truth) != 2 or not all(judged for _, judged in per_truth):
        return None, None
    (low_a, high_a), (low_b, high_b) = [(wilson(*pair), wilson(*pair, side=1)) for pair in per_truth]
    if not (low_a <= high_b and low_b <= high_a) and min(low_a, low_b) < bar:
        return None, None
    right, judged = min(per_truth, key=lambda pair: wilson(*pair))
    return round(right / judged, 4), wilson(right, judged)


def condition(comparisons, name, label):
    """The SQL of the level `label` of the contract's comparison `name`."""
    for comparison in comparisons:
        if comparison["output_column_name"] == name:
            for level in comparison["comparison_levels"]:
                if level["label"] == label:
                    return level["sql_condition"]
    raise SystemExit(f"FAIL train: the contract's {name} comparison has no {label!r} level")


def fits(comparisons, name):
    """The levels of comparison `name` that hold a match (every level but the null one and ELSE), as one SQL."""
    for comparison in comparisons:
        if comparison["output_column_name"] == name:
            held = [level["sql_condition"] for level in comparison["comparison_levels"]
                    if not level.get("is_null_level") and level["sql_condition"] != "ELSE"]
            return "(" + " OR ".join(f"({sql})" for sql in held) + ")"
    raise SystemExit(f"FAIL train: the contract has no {name} comparison")


def splink_comparison(comparison, fixed):
    """The contract's comparison as Splink's settings take it, with the m and u in `fixed` (by level order)."""
    levels = []
    for index, level in enumerate(comparison["comparison_levels"]):
        out = {"sql_condition": level["sql_condition"], "label_for_charts": level["label"]}
        if level.get("is_null_level"):
            out["is_null_level"] = True
        for which in ("m_probability", "u_probability"):
            value = fixed.get(which, {}).get(comparison["output_column_name"], [None] * (index + 1))[index]
            if value is not None:
                out[which] = value
        levels.append(out)
    return {"output_column_name": comparison["output_column_name"], "comparison_levels": levels}


def probabilities(linker, which):
    return {c.output_column_name: [None if level.is_null_level else getattr(level, which)
                                   for level in c.comparison_levels] for c in linker._settings_obj.comparisons}


def sides(con, dataset, model):
    """`dataset`'s Splink sides over the export and its truths; returns (linker, pairs, candidates, truths, views):
    `linker(names, fixed, right)` a Splink linker of the deals and `right` (pairs or candidates) on the comparisons
    `names` with the m and u in `fixed`; `truths` each truth's table and the SQL that judges a candidate right by it;
    `views` each m fit's label table, the comparisons it fits and the truth that labels them."""
    from splink import DuckDBAPI, Linker, SettingsCreator

    comparisons = model["comparisons"]
    con.execute(f"CREATE OR REPLACE TEMP VIEW p AS SELECT * FROM export_pairs WHERE dataset_slug = '{dataset}'")
    # Splink's two sides: the deals, and each pair's candidate (one row per pair, so the blocking is the scoring's);
    # u is fitted over the deals and every distinct candidate, a random pair as the scoring's prior means. Splink
    # stacks both sides into one table, so each side carries the other's columns as typed NULLs.
    types = dict(con.execute("SELECT column_name, column_type FROM (DESCRIBE p)").fetchall())
    deal = DEAL_COLUMNS
    held = {name: f"{name}_r" for name in CANDIDATE_COLUMNS}
    columns = list(dict.fromkeys([*deal, *held]))

    def side(own):
        return ", ".join(f"{own[name]} AS {name}" if name in own
                         else f"CAST(NULL AS {types[deal.get(name) or held[name]]}) AS {name}" for name in columns)

    con.execute(f"CREATE OR REPLACE TABLE sl AS SELECT DISTINCT row_id AS unique_id, row_id, CAST(NULL AS {types['candidate']}) AS candidate, "
                f"CAST(NULL AS {types['lots']}) AS lots, {side(deal)} FROM p")
    con.execute(f"CREATE OR REPLACE TABLE sr AS SELECT row_id || '>' || candidate AS unique_id, row_id, candidate, lots, "
                f"{side(held)} FROM p")
    con.execute(f"CREATE OR REPLACE TABLE sc AS SELECT DISTINCT ON (candidate) candidate AS unique_id, CAST(NULL AS {types['row_id']}) AS row_id, "
                f"candidate, lots, {side(held)} FROM p")
    api = DuckDBAPI(connection=con)
    left = api.register("sl", dataset_display_name=f"deals_{dataset}")
    pairs = api.register("sr", dataset_display_name=f"pairs_{dataset}")
    candidates = api.register("sc", dataset_display_name=f"candidates_{dataset}")

    def linker(names, fixed, right):
        chosen = [splink_comparison(c, fixed) for c in comparisons if c["output_column_name"] in names]
        blocking = ["l.unique_id = r.row_id"] if right is pairs else []
        settings = SettingsCreator(link_type="link_only", unique_id_column_name="unique_id",
                                   blocking_rules_to_generate_predictions=blocking, comparisons=chosen)
        return Linker([left, right], settings)

    names = [c["output_column_name"] for c in comparisons]
    land_names = [name for name in names if name not in BUILDING]
    singles = "SELECT * FROM p WHERE len(lots) = 1"
    zone = fits(comparisons, "zone")
    land_fit = (f"abs(area_l - area_r) < 0.05 AND (jimok_l IS NULL OR jimok_l = jimok_r) AND (zone_l IS NULL OR {zone})")
    sold = condition(comparisons, "owner", "0-120d")
    unique = "GROUP BY row_id HAVING count(DISTINCT lots[1]) = 1"
    con.execute(f"CREATE OR REPLACE TABLE truth_fit AS SELECT row_id, min(lots[1]) AS pnu FROM ({singles}) "
                f"WHERE {land_fit} AND {sold} {unique}")
    if dataset != LAND:
        building = [name for name in names if name in BUILDING]
        year, floor = condition(comparisons, "byear", "exact"), condition(comparisons, "floor", "exact")
        con.execute(f"CREATE OR REPLACE TABLE truth AS SELECT row_id, min(lots[1]) AS pnu FROM ({singles}) "
                    f"WHERE {year} AND {floor} AND (zone_l IS NULL OR {zone}) {unique}")
        views = [("labels_register", land_names, "SELECT * FROM truth"),
                 ("labels_fit", building, "SELECT * FROM truth_fit")]
        con.execute("""CREATE OR REPLACE TABLE truth_site AS
          WITH site AS (SELECT pnu, list(DISTINCT sub_pnu) AS subs FROM export_sub_parcels WHERE sub_pnu IS NOT NULL GROUP BY pnu)
          SELECT t.row_id, t.pnu, list_distinct(list_append(coalesce(s.subs, []), t.pnu)) AS site
          FROM truth t LEFT JOIN site s USING (pnu)""")
        truths = {"truth_site": "(list_contains(q.lots, t.pnu) OR list_has_all(t.site, q.lots))",
                  "truth_fit": "list_contains(q.lots, t.pnu)"}
    else:
        con.execute(f"CREATE OR REPLACE TABLE truth_area AS SELECT row_id, min(lots[1]) AS pnu FROM ({singles}) "
                    f"WHERE {land_fit} {unique}")
        con.execute(f"CREATE OR REPLACE TABLE truth_sold AS SELECT row_id, min(lots[1]) AS pnu FROM ({singles}) "
                    f"WHERE {sold} {unique}")
        views = [("labels_sold", [name for name in names if name != "owner"], "SELECT * FROM truth_sold"),
                 ("labels_area", ["owner"], "SELECT * FROM truth_area")]
        truths = {"truth_sold": "list_contains(q.lots, t.pnu)", "truth_area": "list_contains(q.lots, t.pnu)"}
    return linker, pairs, candidates, truths, views


def fit(con, dataset, model):
    """`dataset`'s m and u fitted on this export, each with the weight `combined` gives it: {"m", "u": {comparison:
    [per level]}, "m_weight": {comparison: labels it was fitted on}, "u_weight": the random pairs u was drawn from}."""
    started = time.time()
    linker, pairs, candidates, _, views = sides(con, dataset, model)
    names = [c["output_column_name"] for c in model["comparisons"]]
    u = linker(names, {}, candidates)
    u.training.estimate_u_using_random_sampling(max_pairs=5e6, seed=1)
    fixed = {"u_probability": probabilities(u, "u_probability"), "m_probability": {}}
    source_l, source_r = f"deals_{dataset}", f"pairs_{dataset}"
    m_weight = {}
    for name, view_names, truth in views:
        # Label pairs: the train half's deals and the one single candidate of their truth's PNU.
        con.execute(f"""CREATE OR REPLACE TABLE {name} AS
          SELECT '{source_l}' AS source_dataset_l, t.row_id AS unique_id_l, '{source_r}' AS source_dataset_r,
                 r.unique_id AS unique_id_r, 1.0 AS clerical_match_score
          FROM ({truth}) t JOIN sr r ON r.row_id = t.row_id AND r.lots = [t.pnu] WHERE {TRAIN.replace('row_id', 't.row_id')}""")
        labelled = con.execute(f"SELECT count(*) FROM {name}").fetchall()[0][0]
        if labelled == 0:
            # A 시도 with no label of a view fits none of its m: it weighs nothing in that view's national m.
            m_weight.update(dict.fromkeys(view_names, 0))
            continue
        k = linker(view_names, fixed, pairs)
        k.training.estimate_m_from_pairwise_labels(name)
        fixed["m_probability"].update({c: v for c, v in probabilities(k, "m_probability").items() if c in view_names})
        m_weight.update(dict.fromkeys(view_names, labelled))
    deals, distinct = (con.execute(f"SELECT count(*) FROM {table}").fetchall()[0][0] for table in ("sl", "sc"))
    return {"m": fixed["m_probability"], "u": fixed["u_probability"], "m_weight": m_weight,
            "u_weight": deals * distinct, "seconds": round(time.time() - started)}


def combined(fits):
    """A dataset's national m and u from the 시도's `fits` (each fit's output): each level's probability weighted by
    what its 시도 fitted it on; a level a 시도 never saw counts as 0 there, a level no 시도 fitted (the null level) stays
    None. Returns the fixed probabilities `measure` and Splink take ({"m_probability", "u_probability"}); refused when
    no 시도 fitted a comparison at all."""
    def mix(which, weight):
        out = {}
        for name in sorted({name for each in fits for name in each[which]}):
            total = sum(weight(each, name) for each in fits)
            if total == 0:
                raise ValueError(f"no 시도 has a label for the {which} of {name}")
            levels = max(len(each[which].get(name) or []) for each in fits)
            rows = [(each[which].get(name) or [None] * levels, weight(each, name)) for each in fits]
            out[name] = [None if all(values[i] is None for values, _ in rows)
                         else sum((values[i] or 0) * w for values, w in rows) / total for i in range(levels)]
        return out

    return {"m_probability": mix("m", lambda each, name: each["m_weight"].get(name, 0)),
            "u_probability": mix("u", lambda each, name: each["u_weight"])}


def digest(fixed):
    """The weights' fingerprint: every 시도 measured under the same one, or their counts do not add."""
    return hashlib.sha256(json.dumps(fixed, sort_keys=True).encode()).hexdigest()[:16]


def measure(con, dataset, model, fixed, inference):
    """`dataset`'s posterior on this export under the weights `fixed`, and each band's (right, judged) per truth on
    the half it was not trained on; returns (the Splink model of those weights, the counts `summed` adds)."""
    started = time.time()
    linker, pairs, _, truths, _ = sides(con, dataset, model)
    names = [c["output_column_name"] for c in model["comparisons"]]
    final = linker(names, fixed, pairs)

    # The scoring's posterior over the pairs (ADR-0662 §1): p normalised per deal over its N candidates, a pair under
    # min_pair_weight left out of the sum.
    prior = final._settings_obj._probability_two_random_records_match
    prior_weight = math.log2(prior / (1 - prior))
    q, floor_weight = inference["prior_in_block"], inference["min_pair_weight"]
    predicted = final.inference.predict(threshold_match_weight=prior_weight + floor_weight)
    con.execute(f"""CREATE OR REPLACE TABLE posterior AS
      WITH b AS (SELECT unique_id_l AS row_id, unique_id_r AS pair, pow(2, match_weight - {prior_weight}) AS bf
                 FROM {predicted.physical_name}),
      n AS (SELECT row_id, count(*) AS n FROM sr GROUP BY 1),
      s AS (SELECT b.row_id, sum(b.bf) AS s FROM b GROUP BY 1),
      r AS (SELECT b.*, n.n, ({q} / n.n) * b.bf / (({q} / n.n) * s.s + {1 - q}) AS p,
                   row_number() OVER (PARTITION BY b.row_id ORDER BY b.bf DESC, b.pair) AS rank
            FROM b JOIN n USING (row_id) JOIN s USING (row_id))
      SELECT r.row_id, r.p, r.rank, sr.lots, {TRAIN.replace('row_id', 'r.row_id')} AS train
      FROM r JOIN sr ON sr.unique_id = r.pair WHERE r.p >= 0.01""")
    predicted.drop_table_from_database_and_remove_from_cache()

    bands = []
    for low, high in BANDS:
        per_truth = [con.execute(f"""SELECT count(*) FILTER (WHERE {right}), count(*) FROM posterior q
                                     JOIN {truth} t USING (row_id) WHERE NOT q.train AND q.p >= {low} AND q.p < {high}""").fetchall()[0]
                     for truth, right in truths.items()]
        top = con.execute(f"SELECT count(*) FROM posterior WHERE NOT train AND rank = 1 AND p >= {low} AND p < {high}").fetchall()[0][0]
        bands.append({"truths": [list(pair) for pair in per_truth], "top_deals": top})
    deals_test = con.execute(f"SELECT count(*) FROM sl WHERE NOT ({TRAIN.replace('row_id', 'unique_id')})").fetchall()[0][0]
    counts = {"weights": digest(fixed), "deals_test": deals_test, "bands": bands,
              "seconds": round(time.time() - started)}
    return final.misc.save_model_to_json(), counts


def summed(dataset, counts, bar):
    """The national measurement of `dataset` from each 시도's `counts` (measure's, all under one weights): each band's
    truths added, then `band_of`; refused when the 시도 were measured under different weights."""
    weights = {each["weights"] for each in counts}
    if len(weights) != 1:
        raise ValueError(f"{dataset} was measured under {len(weights)} weights, not one")
    bands = []
    for index, (low, high) in enumerate(BANDS):
        per_truth = [tuple(map(sum, zip(*truth, strict=True)))
                     for truth in zip(*(each["bands"][index]["truths"] for each in counts), strict=True)]
        precision, wilson_low = band_of(per_truth, bar)
        bands.append({"p_min": low, "p_max": min(high, 1.0), "truths": [list(pair) for pair in per_truth],
                      "precision": precision, "precision_wilson_low": wilson_low,
                      "top_deals": sum(each["bands"][index]["top_deals"] for each in counts)})
    return {"dataset": dataset, "weights": weights.pop(), "deals_test": sum(each["deals_test"] for each in counts),
            "bands": bands,
            "linked_top_deals": sum(b["top_deals"] for b in bands if (b["precision_wilson_low"] or 0) >= bar)}


def inference_of(export):
    """The `place_inference` the export's pairs were made under."""
    with open(os.path.join(export, "place_inference.json"), encoding="utf-8") as handle:
        return json.load(handle)


def run(export, memory="12GB", weights=None):
    """Every dataset of the export's place_inference with pairs in it: {dataset: its fit} without `weights`, else
    {dataset: (its Splink model, its counts)} under `weights` ({dataset: the fixed probabilities `combined` gave})."""
    import duckdb

    inference = inference_of(export)
    con = duckdb.connect()
    # The container's own disk: the export's volume is the export container's, read-only here (infra/aws matching.tf).
    temp = os.path.join(tempfile.gettempdir(), "train_masked_lots")
    con.execute(f"SET memory_limit='{memory}'; SET temp_directory='{temp}'; SET max_temp_directory_size='40GB'; "
                "SET lambda_syntax='ENABLE_SINGLE_ARROW'")
    for name in ("pairs", "sub_parcels"):
        # A view: each dataset's pairs are read from the file when its tables are made, never the whole export at once.
        con.execute(f"CREATE VIEW export_{name} AS SELECT * FROM read_parquet('{export}/{name}.parquet')")
    present = {row[0] for row in con.execute("SELECT DISTINCT dataset_slug FROM export_pairs").fetchall()}
    models = {dataset: model for dataset, model in inference["models"].items() if dataset in present}
    if weights is None:
        return {dataset: fit(con, dataset, model) for dataset, model in models.items()}
    # A dataset no 시도 fitted has no weights; one that has weights but no pairs here counts nothing in this 시도.
    return {dataset: measure(con, dataset, model, weights[dataset], inference)
            for dataset, model in models.items() if dataset in weights}


def both_passes(export, memory="12GB"):
    """{dataset: (model, measurement)} of one export, as one 시도 trained alone: its fit is the national weights."""
    weights = {dataset: combined([each]) for dataset, each in run(export, memory).items()}
    bar = inference_of(export)["precision_bar"]
    return {dataset: (model, summed(dataset, [counts], bar))
            for dataset, (model, counts) in run(export, memory, weights).items()}


def pipes_main():
    from dagster_pipes import open_dagster_pipes

    with open_dagster_pipes() as pipes:
        extras = pipes.extras
        results = run(extras["export"], extras["memory"], extras.get("weights"))
        if extras.get("weights") is not None:
            results = {dataset: {"model": model, "counts": counts} for dataset, (model, counts) in results.items()}
        pipes.log.info(f"train: {len(results)} datasets")
        pipes.report_asset_materialization(metadata={
            dataset: {"raw_value": value, "type": "json"} for dataset, value in results.items()})


def main(argv):
    if os.environ.get("DAGSTER_PIPES_CONTEXT"):
        pipes_main()
        return 0
    if len(argv) != 3:
        print("usage: train_masked_lots.py <export dir> <out dir>", file=sys.stderr)
        return 2
    export, out = argv[1:]
    os.makedirs(out, exist_ok=True)
    for dataset, (model, measured) in both_passes(export).items():
        tag = dataset.replace("real_transaction_", "")
        for kind, value in (("model", model), ("buckets", measured)):
            with open(os.path.join(out, f"{tag}.{kind}.json"), "w", encoding="utf-8") as handle:
                json.dump(value, handle, ensure_ascii=False, indent=1)
        print({k: v for k, v in measured.items() if k != "bands"}, flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
