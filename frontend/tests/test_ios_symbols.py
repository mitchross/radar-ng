import importlib.util
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

script = Path(__file__).resolve().parents[1] / "scripts/ios-symbols.py"
spec = importlib.util.spec_from_file_location("ios_symbols", script)
symbols = importlib.util.module_from_spec(spec)
spec.loader.exec_module(symbols)


class SymbolChecks(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.pending = Path(tmp.name)
        for change in (
            patch.object(symbols, "PENDING", self.pending),
            patch.object(sys, "argv", [str(script)]),
            patch.dict(os.environ, SENTRY_URL="https://glitchtip.vanillax.me/",
                       SENTRY_ORG="homelab", SENTRY_PROJECT="radar-ng", SENTRY_AUTH_TOKEN="test"),
        ):
            change.start()
            self.addCleanup(change.stop)
        self.addCleanup(os.umask, os.umask(0o077))

    def test_requires_private_destination_and_token(self):
        for key, value in (("SENTRY_URL", "https://example.org/"), ("SENTRY_AUTH_TOKEN", "")):
            with patch.dict(os.environ, {key: value}), self.assertRaises(SystemExit):
                symbols.main()

    def test_rejects_archive_missing_one_watch_architecture(self):
        with patch.object(symbols, "ARCHIVE", self.pending), \
             patch.object(symbols, "remember", return_value={"arm64"}), \
             patch.object(symbols, "bundle_info", return_value={"CFBundleExecutable": "app"}), \
             patch.object(symbols, "uuids", side_effect=[{"arm64"}, {"arm64", "arm64_32"}]):
            for name in symbols.TARGETS:
                (self.pending / "dSYMs" / (Path(name).name + ".dSYM")).mkdir(parents=True)
            with self.assertRaisesRegex(RuntimeError, "Watch"):
                symbols.capture()

    def test_upload_success_without_confirmation_blocks_testflight_and_retries(self):
        watch = self.pending / "a.dSYM"
        watch.mkdir()
        initial = {"maplibre", "a"}
        with patch.object(symbols, "capture", return_value=({"a", "b"}, {"maplibre"}, "1.0.0")), \
             patch.object(symbols, "uuids", return_value={"a", "b"}), \
             patch.object(symbols, "uploaded", side_effect=[initial, initial, initial, initial | {"b"}]), \
             patch.object(symbols.subprocess, "run") as upload:
            with self.assertRaisesRegex(SystemExit, "missing native symbols: b"):
                symbols.main()
            self.assertTrue(watch.exists())
            symbols.main()
            self.assertEqual(upload.call_count, 2)
            self.assertFalse(watch.exists())
