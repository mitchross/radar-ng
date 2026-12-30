import io
import tempfile
import unittest
from datetime import datetime, timedelta
from pathlib import Path
from unittest.mock import patch

import numpy as np
from PIL import Image

import play_radar
import storm_replay as replay


class ReplayTest(unittest.TestCase):
    def test_no_future_inputs_or_shifted_truth(self):
        target = datetime(2025, 5, 16, 20)
        keys = [
            f"scan_{target + timedelta(minutes=m):%Y%m%d-%H%M%S}.grib2.gz"
            for m in (-15, -10, -5, 0, 1, *replay.LEADS)
        ]
        chosen = replay.select(keys, target)
        self.assertEqual(chosen[3][0], target)
        self.assertEqual(chosen[4][0], target + timedelta(minutes=10))
        with self.assertRaises(ValueError):
            replay.select(keys[:-1], target)

    def test_known_observations_and_empty_union(self):
        pred = np.array([20, 25, np.nan, 50, 50])
        obs = np.array([20, -99, 45, -999, np.nan])
        self.assertEqual(replay.score(pred, obs, 20), (3, 1, 1, 1, 1 / 3))
        self.assertIsNone(replay.score(pred, obs, 60)[-1])


class PlaybackTest(unittest.TestCase):
    @patch.object(play_radar, "fetch")
    def test_observed_then_predicted(self, fetch):
        index = b'{"host":"https://test","radar":{"past":[{"time":1,"path":"/v2/radar/past/1"}],"nowcast":[{"time":2,"path":"/v2/radar/nowcast/1/2"}]}}'
        tile = io.BytesIO()
        Image.new("RGBA", (256, 256)).save(tile, "PNG")
        fetch.side_effect = [index, tile.getvalue(), tile.getvalue()]
        with tempfile.TemporaryDirectory() as root:
            output = Path(root) / "sample.gif"
            report = play_radar.playback("https://test", "6/16/23", output)
            self.assertEqual(report["response_body_bytes"], len(index) + 2 * len(tile.getvalue()))
            with Image.open(output) as image:
                self.assertEqual(image.n_frames, 2)
        fetch.assert_called_with("https://test/v2/radar/nowcast/1/2/256/6/16/23/2/1_1.png")

    @patch.object(play_radar, "fetch", return_value=b'{"host":"https://other"}')
    def test_unexpected_host(self, fetch):
        with self.assertRaises(ValueError):
            play_radar.playback("https://test", "6/16/23", None)
        fetch.assert_called_once()
