"""Exercise a self-hosted RainViewer-compatible server and save one tile's playback."""

import argparse
import io
import json
import re
from datetime import datetime, timezone
from pathlib import Path
from urllib.request import HTTPRedirectHandler, build_opener

from PIL import Image, ImageDraw


class NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, *args):
        return None


def fetch(url):
    with build_opener(NoRedirect).open(url, timeout=15) as response:
        return response.read(2 * 1024 * 1024)


def playback(origin, tile, output):
    index = fetch(origin + "/public/weather-maps.json")
    doc = json.loads(index)
    if doc["host"].rstrip("/") != origin:
        raise ValueError("Expected a same-origin tile host")
    total = len(index)
    images = []
    for group in ("past", "nowcast"):
        frames = doc["radar"].get(group, [])
        if group == "past" and not frames:
            raise ValueError("Missing observed frames")
        times = [f["time"] for f in frames]
        if times != sorted(set(times)):
            raise ValueError(f"Check {group} frame order or duplicates")
        for frame in frames[-12:]:
            path = frame["path"]
            if not re.fullmatch(r"/v2/radar/(?:past/|nowcast/[0-9]+/)?[0-9]+", path):
                raise ValueError(f"Unexpected radar path {path}")
            raw = fetch(f"{origin}{path}/256/{tile}/2/1_1.png")
            total += len(raw)
            with Image.open(io.BytesIO(raw), formats=["PNG"]) as image:
                if image.size != (256, 256):
                    raise ValueError(f"Wrong tile size for {path}")
                canvas = Image.new("RGBA", (256, 280), "#141426")
                canvas.alpha_composite(image.convert("RGBA"))
                stamp = datetime.fromtimestamp(frame["time"], timezone.utc)
                ImageDraw.Draw(canvas).text((6, 262), f"{group}  {stamp:%Y-%m-%d %H:%M:%S} UTC")
                images.append(canvas.convert("RGB"))
    with output.open("xb") as file:
        images[0].save(file, format="GIF", save_all=True, append_images=images[1:], duration=500, loop=0)
    return {"frames": len(images), "response_body_bytes": total}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("origin", help="Trusted local test server, including scheme and port")
    parser.add_argument("output", type=Path)
    parser.add_argument("--tile", default="6/16/23", help="z/x/y at zoom 4 to 6")
    args = parser.parse_args()
    if not re.fullmatch("[4-6]/[0-9]+/[0-9]+", args.tile):
        parser.error("Expected z/x/y at zoom 4 to 6")
    print(json.dumps(playback(args.origin.rstrip("/"), args.tile, args.output)))
