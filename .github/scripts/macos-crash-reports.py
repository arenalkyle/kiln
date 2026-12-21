"""Prints the crash reports macOS wrote for Kiln processes (run by CI after a failure)."""

import glob
import json
import os
import time

PATTERN = os.path.expanduser("~/Library/Logs/DiagnosticReports/**/kiln*.ips")


def reports():
    return sorted(glob.glob(PATTERN, recursive=True), key=os.path.getmtime)


def frame(f, images):
    image = images[f["imageIndex"]] if 0 <= f.get("imageIndex", -1) < len(images) else {}
    where = f.get("symbol") or hex(image.get("base", 0) + f.get("imageOffset", 0))
    line = f"{image.get('name', '?'):<28} {where} + {f.get('symbolLocation', f.get('imageOffset', 0))}"
    if "sourceFile" in f:
        line += f"  ({f['sourceFile']}:{f.get('sourceLine')})"
    return line


def show(path):
    print(f"===== {path}")
    with open(path, encoding="utf-8", errors="replace") as fh:
        fh.readline()  # one-line header
        body = fh.read()
    try:
        report = json.loads(body)
    except ValueError:
        print(body[:20000])
        return
    for key in ("procName", "exception", "termination", "asi", "vmRegionInfo", "ktriageinfo"):
        if key in report:
            print(f"{key}: {report[key]}")
    images = report.get("usedImages", [])
    faulting = report.get("faultingThread")
    for n, thread in enumerate(report.get("threads", [])):
        frames = thread.get("frames", [])
        limit = 80 if n == faulting else 6
        mark = " (crashed)" if n == faulting else ""
        print(f"-- thread {n} {thread.get('name') or thread.get('queue') or ''}{mark}")
        for i, f in enumerate(frames[:limit]):
            print(f"   {i:>2} {frame(f, images)}")
        # A stack overflow is deep: show where it started too.
        if len(frames) > limit and n == faulting:
            print(f"   ... {len(frames) - limit} more, last five:")
            for f in frames[-5:]:
                print(f"      {frame(f, images)}")


# ReportCrash writes a report some seconds after the process has died.
for _ in range(30):
    if reports():
        time.sleep(5)
        break
    time.sleep(2)
found = reports()
print(f"{len(found)} crash report(s)")
for path in found[-4:]:
    show(path)
