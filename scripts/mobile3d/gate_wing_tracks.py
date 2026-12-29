#!/usr/bin/env python3
"""Select tracked wing observations with corroboration in retained native views."""

import argparse
from pathlib import Path

from compare_native_folds import write_json
from hand_proxy import read_json
from prepare_native_folds import read_native
from wing_proxy import WING_MARKS, line_fit


MIN_VIEWS = 3
MAX_ERROR_PX = 2.5


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("manifest", "camera", "manual", "tracks", "out"):
        parser.add_argument(f"--{name}", type=Path, required=True)
    args = parser.parse_args()
    manifest = read_native(args.manifest)
    views = {view["direction"]: view for view in manifest["views"]
             if all(frame["status"] == "present" for frame in view["slots"])}
    excluded = {view["direction"] for view in manifest["views"]} - views.keys()
    camera = read_json(args.camera)
    if any(str(d) in row["errors_px"] for row in camera["fit"]["landmarks"] for d in excluded):
        raise ValueError("the fold camera includes a withheld direction")
    if len(views) < MIN_VIEWS or not excluded:
        raise ValueError("expected at least three complete retained views and a withheld view")
    slots = set.intersection(*(set(frame["slot"] for frame in view["slots"]) for view in views.values()))
    manual = {(row["slot"], row["name"]) for row in read_json(args.manual)}
    predictions = read_json(args.tracks)
    accepted = []
    for slot, facings in sorted(predictions.items(), key=lambda row: int(row[0])):
        slot = int(slot)
        if slot not in slots:
            raise ValueError(f"unknown or incomplete tracked slot {slot}")
        for name in sorted(WING_MARKS):
            if (slot, name) in manual:
                continue
            pixels = {d: frame[name] for d, frame in facings.items() if int(d) in views and name in frame}
            if len(pixels) < MIN_VIEWS:
                continue
            record = {"slot": slot, "name": name, "pixels": pixels}
            _, error, valid = line_fit(record, views, camera)
            if valid and error <= MAX_ERROR_PX:
                accepted.append(record)
    write_json(args.out, accepted)
    print(f"Accepted {len(accepted)} records with {sum(len(row['pixels']) for row in accepted)} view observations")


if __name__ == "__main__":
    main()
