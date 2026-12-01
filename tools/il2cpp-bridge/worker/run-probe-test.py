"""Offline tests for native Unity log diagnostics."""
import importlib
import unittest

probe = importlib.import_module("run-probe")


class UnityLogTest(unittest.TestCase):
    def test_contextual_exception_requires_a_managed_frame(self):
        report, resource = probe.inspect_unity_log(iter([
            "[loader] ArgumentException: just text\n", "not a frame\n",
            "[loader] System.ArgumentException: invalid\n", "  at Game.Load ()\n",
            "NullReferenceException: another error\n", "  at Game.Start ()\n",
        ]))
        self.assertIsNone(resource)
        self.assertEqual([x["line"] for x in report], [3, 5])
        self.assertEqual([x["type"] for x in report], ["System.ArgumentException", "NullReferenceException"])
        self.assertNotIn("another error", report[0]["details"])

    def test_resource_failure_still_checked_after_exception_limit(self):
        def lines():
            for _ in range(100):
                yield "Exception: bad\n"
            yield from ("ordinary line\n" for _ in range(1000))
            yield "Failed to read data for the ASSETBUNDLE 'unit.ab'.\n"
            yield "Can not load assetbundle: ignored\n"

        report, resource = probe.inspect_unity_log(lines(), ("failed to read data for the assetbundle",
                                                           "can not load assetbundle:"))
        self.assertEqual(len(report), 64)
        self.assertEqual(resource, {"line": 1101, "details": "Failed to read data for the ASSETBUNDLE 'unit.ab'."})

    def test_empty_log_and_final_unterminated_exception(self):
        self.assertEqual(probe.inspect_unity_log(iter(())), ([], None))
        report, _ = probe.inspect_unity_log(iter(["ArgumentException: final"]))
        self.assertEqual(report[0]["details"], "ArgumentException: final")


if __name__ == "__main__":
    unittest.main()
