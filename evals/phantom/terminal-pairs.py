"""Interleave two optimized SwiftTerm replays one sample at a time."""
import json
from statistics import median
import subprocess
import sys


def trial(process, name, iteration):
    process.stdin.write("\n")
    process.stdin.flush()
    reply = process.stdout.readline().split()
    if len(reply) != 3 or reply[:2] != [name, str(iteration)] or int(reply[2]) <= 0:
        raise RuntimeError(f"Unexpected {name} sample {iteration}: {reply}")
    return int(reply[2]) / 1e6


def compare(previous, candidate, mode="--grid"):
    cases = {"--screen": ("linefeed", "lines", "columns", "protected"),
             "--erase": ("progress", "panel", "rectangle"),
             "--scroll": ("stream", "footer"),
             "--paint": ("code", "styled", "mixed", "plain", "export"),
             "--resize": ("resize",),
             "--grid": ("ascii", "color", "mixed", "wide", "clusters", "resize")}[mode]
    children = []
    try:
        for binary in (previous, candidate):
            children.append(subprocess.Popen([binary, mode, "--paired"], stdin=subprocess.PIPE,
                                             stdout=subprocess.PIPE, text=True))
        for name in cases:
            samples = [[], []]
            for i in range(26):
                for index in ((0, 1) if i % 2 == 0 else (1, 0)):
                    cpu_ms = trial(children[index], name, i)
                    if i >= 2:
                        samples[index].append(cpu_ms)
            before, after = map(median, samples)
            ratios = [b / a for a, b in zip(*samples)]
            print(json.dumps(dict(case=name, samples=len(ratios), before_ms=round(before, 4),
                                  after_ms=round(after, 4), paired_factor=round(median(ratios), 4),
                                  faster=sum(r < 1 for r in ratios))), flush=True)
        for child in children:
            child.stdin.close()
            if child.stdout.read() or child.wait() != 0:
                raise RuntimeError("Incomplete comparison")
    finally:
        for child in children:
            if child.poll() is None:
                child.terminate()
                child.wait()


if __name__ == "__main__":
    compare(*sys.argv[1:])
