import unittest
from maps20_field import review, template


class FieldReview(unittest.TestCase):
    def setUp(self):
        self.city = dict(pin=dict(region_id="sa-riyadh-ruh"), objects=dict(tiles=dict(sha256="abc")))
        self.form = template(self.city)
        self.form["trips"] = [dict(case=1, observed_s=150, routing_violation=False,
                                   eta_s=dict(spector=135, apple=210, yandex=None)),
                              dict(case=2, observed_s=150, routing_violation=True,
                                   eta_s=dict(spector=None, apple=180, yandex=145))]
        self.form["search"] = [dict(case=1, kind="building", rank=dict(spector=0, apple=None, yandex=1))]

    def test_paired_only_and_misses(self):
        r = review(self.city, dict(self.form, independent_review=True, consent_confirmed=True))
        self.assertEqual(r["missing_eta"], 1)
        self.assertEqual(r["eta_mae_s"], 15)
        self.assertEqual(r["paired_mae_seconds"]["apple"]["comparator"], 60)
        self.assertEqual(r["paired_mae_seconds"]["yandex"]["cases"], 0)
        self.assertEqual(r["paired_top5_percent"]["yandex"]["spector"], 0)
        self.assertEqual(r["routing_violations"], 1)
        self.assertFalse(r["live_authorized"])

    def test_no_field_events_without_attestation(self):
        with self.assertRaises(ValueError):
            review(self.city, self.form)
        empty = review(self.city, template(self.city))
        self.assertIsNone(empty["eta_mae_s"])
        self.assertEqual(empty["trips_remaining"], 50)

    def test_reject_private_fields_and_duplicates(self):
        form = dict(self.form, independent_review=True, consent_confirmed=True)
        with self.assertRaises(ValueError):
            review(self.city, dict(form, trips=form["trips"] * 2))
        with self.assertRaises(ValueError):
            review(self.city, dict(form, tiles_sha256="def"))
        form["search"][0]["address"] = "unexpected"
        with self.assertRaises(ValueError):
            review(self.city, form)


if __name__ == "__main__":
    unittest.main()
