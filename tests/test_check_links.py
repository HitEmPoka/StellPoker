"""Unit tests for the Markdown link checker."""

import importlib.util
import json
import pathlib
import tempfile
import unittest
import urllib.error
from unittest import mock

SCRIPT_PATH = pathlib.Path(__file__).parent.parent / "scripts" / "check_links.py"


class TestLinkChecker(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        spec = importlib.util.spec_from_file_location("check_links", str(SCRIPT_PATH))
        cls.module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(cls.module)

    def test_fails_on_broken_internal_link_and_passes_valid(self):
        with tempfile.TemporaryDirectory() as tmpdir:
            root = pathlib.Path(tmpdir)
            (root / "target.md").write_text("# Target Heading\n", encoding="utf-8")
            (root / "README.md").write_text(
                "[ok](target.md#target-heading)\n[broken](missing.md)\n",
                encoding="utf-8",
            )
            ignore_path = root / "ignore.json"
            ignore_path.write_text(json.dumps({"ignore": []}), encoding="utf-8")

            rc = self.module.run_check(
                root=root,
                ignore_file=ignore_path,
                check_external=False,
                timeout=1.0,
                retries=0,
                fail_external=False,
            )
            self.assertEqual(rc, 1)

    def test_warns_on_broken_external_link_without_failing(self):
        with tempfile.TemporaryDirectory() as tmpdir:
            root = pathlib.Path(tmpdir)
            (root / "README.md").write_text(
                "[ext](https://broken.invalid/path)\n",
                encoding="utf-8",
            )
            ignore_path = root / "ignore.json"
            ignore_path.write_text(json.dumps({"ignore": []}), encoding="utf-8")

            with mock.patch.object(
                self.module, "check_external_url", return_value=(False, "HTTP 404")
            ):
                rc = self.module.run_check(
                    root=root,
                    ignore_file=ignore_path,
                    check_external=True,
                    timeout=1.0,
                    retries=1,
                    fail_external=False,
                )
            self.assertEqual(rc, 0)

    def test_ignore_list_requires_reason_and_skips_matching_links(self):
        with tempfile.TemporaryDirectory() as tmpdir:
            root = pathlib.Path(tmpdir)
            (root / "README.md").write_text(
                "[local](http://localhost:3000)\n",
                encoding="utf-8",
            )
            ignore_path = root / "ignore.json"
            ignore_path.write_text(
                json.dumps({
                    "ignore": [
                        {"pattern": "^http://localhost:3000$", "reason": "local dev server"}
                    ]
                }),
                encoding="utf-8",
            )

            with mock.patch.object(self.module, "check_external_url") as ext_mock:
                rc = self.module.run_check(
                    root=root,
                    ignore_file=ignore_path,
                    check_external=True,
                    timeout=1.0,
                    retries=0,
                    fail_external=True,
                )
            self.assertEqual(rc, 0)
            ext_mock.assert_not_called()

    def test_external_retry_recovers_after_transient_error(self):
        resp_ok = mock.MagicMock()
        resp_ok.status = 200
        resp_ok.__enter__.return_value = resp_ok
        resp_ok.__exit__.return_value = False

        err_503 = urllib.error.HTTPError("https://example.test", 503, "Unavailable", {}, None)
        with mock.patch.object(self.module.time, "sleep"), \
                mock.patch.object(self.module.urllib.request, "urlopen", side_effect=[err_503, resp_ok]):
            ok, detail = self.module.check_external_url("https://example.test", timeout=1.0, retries=1)
        self.assertTrue(ok)
        self.assertEqual(detail, "HTTP 200")


if __name__ == "__main__":
    unittest.main()
