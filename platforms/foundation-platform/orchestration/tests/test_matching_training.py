"""The masked-lot training program (root ADR-0662 §5, orchestration/dagster/matching/train_masked_lots.py): the band
arithmetic, the 시도's fits combined into national weights and their counts added, and both passes over a synthetic
export (PNU 99999…, never real data) where Splink is installed."""

import importlib.util
import json
import pathlib
import random
import tempfile
import unittest

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
PROGRAM = PLATFORM / "orchestration" / "dagster" / "matching" / "train_masked_lots.py"
CONTRACT = PLATFORM / "datasets/sources/rt-molit/rt-molit-real-transaction.contract.json"
spec = importlib.util.spec_from_file_location("train_masked_lots", PROGRAM)
train = importlib.util.module_from_spec(spec)
spec.loader.exec_module(train)

try:
    import duckdb  # noqa: F401
    import splink  # noqa: F401

    TRAINS = True
except ImportError:
    TRAINS = False


class Bands(unittest.TestCase):
    def test_wilson_is_the_95_low_end_and_nothing_judged_is_no_measurement(self):
        self.assertEqual(train.wilson(936, 939), 0.9906)
        self.assertEqual(train.wilson(0, 10), 0.0)
        self.assertIsNone(train.wilson(0, 0))

    def test_the_high_end_mirrors_the_low_end(self):
        self.assertEqual(train.wilson(50, 100, side=1), round(1 - train.wilson(50, 100), 4))

    def test_truths_that_agree_measure_the_band_at_the_lower_low(self):
        self.assertEqual(train.band_of([(90, 100), (85, 100)], 0.99), (0.85, train.wilson(85, 100)))

    def test_truths_apart_but_both_over_the_bar_measure_the_band_at_the_lower_low(self):
        self.assertEqual(train.band_of([(99990, 100000), (9960, 10000)], 0.99), (0.996, train.wilson(9960, 10000)))

    def test_truths_apart_with_one_under_the_bar_leave_the_band_unmeasured(self):
        self.assertEqual(train.band_of([(99990, 100000), (900, 1000)], 0.99), (None, None))

    def test_a_truth_that_judged_nothing_leaves_the_band_unmeasured(self):
        self.assertEqual(train.band_of([(99, 100), (0, 0)], 0.99), (None, None))


class TheNationFromItsSido(unittest.TestCase):
    def fit(self, m, u, labels, pairs):
        return {"m": {"area": [None, *m]}, "u": {"area": [None, *u]}, "m_weight": {"area": labels}, "u_weight": pairs}

    def test_each_level_is_the_sido_weighted_by_what_each_fitted_it_on(self):
        nation = train.combined([self.fit([0.9, 0.1], [0.01, 0.99], 300, 1000), self.fit([0.6, 0.4], [0.03, 0.97], 100, 3000)])
        self.assertEqual(nation["m_probability"]["area"][0], None, "the null level stays unfitted")
        self.assertAlmostEqual(nation["m_probability"]["area"][1], (0.9 * 300 + 0.6 * 100) / 400)
        self.assertAlmostEqual(nation["u_probability"]["area"][1], (0.01 * 1000 + 0.03 * 3000) / 4000)

    def test_a_sido_without_labels_weighs_nothing_and_a_level_it_never_saw_counts_zero(self):
        empty = {"m": {}, "u": {"area": [None, 0.5, 0.5]}, "m_weight": {"area": 0}, "u_weight": 10}
        unseen = self.fit([None, 1.0], [0.2, 0.8], 100, 10)
        nation = train.combined([self.fit([0.8, 0.2], [0.2, 0.8], 100, 10), empty, unseen])
        self.assertAlmostEqual(nation["m_probability"]["area"][1], 0.4)
        self.assertAlmostEqual(nation["m_probability"]["area"][2], 0.6)

    def test_no_label_anywhere_is_refused(self):
        with self.assertRaises(ValueError):
            train.combined([self.fit([0.8, 0.2], [0.2, 0.8], 0, 10)])

    def test_the_bands_add_the_sidos_truths_under_one_weights_and_refuse_two(self):
        def counts(weights, right):
            bands = [{"truths": [[right, 100], [right, 100]], "top_deals": 7} for _ in train.BANDS]
            return {"weights": weights, "deals_test": 50, "bands": bands}

        measured = train.summed("d", [counts("w", 100), counts("w", 99)], 0.99)
        self.assertEqual(measured["bands"][0]["truths"], [[199, 200], [199, 200]])
        self.assertEqual(measured["bands"][0]["precision"], 0.995)
        self.assertEqual((measured["deals_test"], measured["bands"][0]["top_deals"]), (100, 14))
        with self.assertRaises(ValueError):
            train.summed("d", [counts("w", 100), counts("v", 100)], 0.99)


def synthetic_export(directory, deals=400):
    """Each deal's block: its parcel (area, zone, sale, building as the deal says) and two others."""
    import duckdb

    rng = random.Random(7)
    rows = []
    for index in range(deals):
        dataset = "real_transaction_industrial_trade" if index % 2 else "real_transaction_land_trade"
        row_id = f"{dataset}|2025|{index:05d}"
        area, year, floor = rng.randint(300, 5000), rng.randint(1990, 2020), rng.randint(100, 3000)
        for slot in range(3):
            right = slot == 0
            pnu = f"99999{index:05d}1{slot:04d}0000"
            rows.append({
                "dataset_slug": dataset, "row_id": row_id, "candidate": pnu, "lots": [pnu],
                "area_l": float(area), "zone_l": "계획관리지역", "jimok_l": "공장용지" if dataset != train.LAND else "전",
                "deal_date_l": "2025-03-01",
                "building_year_l": year if dataset != train.LAND else None,
                "floor_area_l": float(floor) if dataset != train.LAND else None,
                "area_r": float(area if right else rng.randint(300, 5000)),
                "zone_r": "계획관리지역" if right or rng.random() < 0.5 else "생산관리지역",
                "jimok_r": ("공장용지" if dataset != train.LAND else "전") if right or rng.random() < 0.5 else "대",
                "sold_on_r": ["2025-04-01"] if right else ([] if rng.random() < 0.7 else ["2023-01-01"]),
                "owner_file_end_r": "2025-12-31",
                "years_r": [year] if right else [rng.randint(1990, 2020)],
                "floors_r": [float(floor)] if right else [float(rng.randint(100, 3000))],
                "floor_sum_r": float(floor if right else rng.randint(100, 3000)),
            })
    con = duckdb.connect()
    path = pathlib.Path(directory) / "rows.json"
    path.write_text(json.dumps(rows, ensure_ascii=False), encoding="utf-8")
    con.execute(f"""COPY (SELECT dataset_slug, row_id, candidate, lots::VARCHAR[] AS lots, area_l, zone_l, jimok_l,
        deal_date_l::DATE AS deal_date_l, building_year_l::INTEGER AS building_year_l, floor_area_l, area_r, zone_r,
        jimok_r, sold_on_r::DATE[] AS sold_on_r, owner_file_end_r::DATE AS owner_file_end_r,
        years_r::INTEGER[] AS years_r, floors_r::DOUBLE[] AS floors_r, floor_sum_r
        FROM read_json('{path.as_posix()}')) TO '{directory}/pairs.parquet' (FORMAT parquet)""")
    con.execute(f"COPY (SELECT '' AS pnu, '' AS sub_pnu WHERE false) TO '{directory}/sub_parcels.parquet' (FORMAT parquet)")
    inference = json.loads(CONTRACT.read_text(encoding="utf-8"))["place_inference"]
    (pathlib.Path(directory) / "place_inference.json").write_text(json.dumps(inference, ensure_ascii=False), encoding="utf-8")


@unittest.skipUnless(TRAINS, "Splink and DuckDB are the matching image's, not this runner's")
class Training(unittest.TestCase):
    def test_each_dataset_with_pairs_gets_a_model_and_its_top_band_is_right(self):
        inference = json.loads(CONTRACT.read_text(encoding="utf-8"))["place_inference"]
        with tempfile.TemporaryDirectory() as directory:
            synthetic_export(directory)
            results = train.both_passes(pathlib.Path(directory).as_posix(), memory="2GB")
        self.assertEqual(set(results), {"real_transaction_industrial_trade", "real_transaction_land_trade"})
        for dataset, (model, measured) in results.items():
            self.assertEqual({c["output_column_name"] for c in model["comparisons"]},
                             {c["output_column_name"] for c in inference["models"][dataset]["comparisons"]})
            top = measured["bands"][0]
            self.assertTrue(all(judged and right == judged for right, judged in top["truths"]), (dataset, top))
            self.assertEqual(top["precision"], 1.0, dataset)


if __name__ == "__main__":
    unittest.main()
