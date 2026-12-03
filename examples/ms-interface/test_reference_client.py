import pathlib
import runpy
import unittest


client = runpy.run_path(str(pathlib.Path(__file__).with_name("reference-client.py")))
event_sequence = client["event_sequence"]
ResnapshotRequired = client["ResnapshotRequired"]


class EventSequenceTests(unittest.TestCase):
    def test_in_order_and_duplicate_events_preserve_the_snapshot_boundary(self):
        self.assertEqual(event_sequence({"sequence": 8}, 7), 8)
        self.assertEqual(event_sequence({"sequence": 7}, 7), 7)
        self.assertEqual(event_sequence({"sequence": 6}, 7), 7)

    def test_missing_event_requires_a_new_snapshot(self):
        with self.assertRaises(ResnapshotRequired):
            event_sequence({"sequence": 9}, 7)

    def test_malformed_wire_sequences_are_not_treated_as_old_events(self):
        for value in (-1, 1 << 64, True, "8", None):
            with self.subTest(value=value):
                with self.assertRaisesRegex(RuntimeError, "invalid event sequence"):
                    event_sequence({"sequence": value}, 7)


if __name__ == "__main__":
    unittest.main()
