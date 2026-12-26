"""Time Ferrum against what macOS uses for the same work.

    python3 scripts/compare.py [--files 50000]

Makes a folder with empty files in the home folder, because Spotlight does not
index temporary folders, and removes it at the end. Nothing needs a window or a
permission. This does not time the Finder app itself: its search is Spotlight, and
its lists come from the system calls that FileManager uses, but its window adds
work that only a recording of the screen can show.
"""
import argparse
import os
from pathlib import Path
import platform
import random
import shutil
import statistics
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
RUNS = 7
PATIENCE = 90  # Seconds for Spotlight to know every file.
ENDINGS = ["pdf", "txt", "png", "jpg", "docx", "xlsx", "rs", "json", "mp4", "zip"]
WORDS = ["report", "invoice", "photo", "notes", "budget", "plan", "draft", "summary"]


def run(*command):
    done = subprocess.run([str(part) for part in command], check=True, capture_output=True, text=True)
    return done.stdout


def timed(*command):
    """Milliseconds and a count, as the measured programs print them."""
    return [(float(ms), int(count)) for ms, count in (line.split() for line in run(*command).splitlines())]


def spotlight(folder, question):
    start = time.perf_counter()
    lines = run("mdfind", "-onlyin", folder, question).splitlines()
    return (time.perf_counter() - start) * 1000, len(lines)


def stalled():
    """Why Spotlight cannot learn about new files, or None."""
    state = subprocess.run(["mdutil", "-s", "/System/Volumes/Data"], capture_output=True, text=True).stdout
    return next((line.strip() for line in state.splitlines()
                 if "read-only" in line or "disabled" in line), None)


def walk(folder, *test):
    start = time.perf_counter()
    lines = run("find", folder, "-type", "f", *test).splitlines()
    return (time.perf_counter() - start) * 1000, len(lines)


def turns(**ways):
    """Let every way run in turn, so that a busy moment hits all of them."""
    results = {name: [] for name in ways}
    for number in range(RUNS):
        names = list(ways)
        for name in names[number % len(names):] + names[:number % len(names)]:
            results[name].append(ways[name]())
    return results


def report(title, results):
    counts = {count for runs in results.values() for _, count in runs}
    print(f"\n### {title}\n\n| | Median | Fastest | Slowest | Items |\n| --- | ---: | ---: | ---: | ---: |")
    for name, runs in results.items():
        times = [ms for ms, _ in runs]
        items = "/".join(f"{count:,}" for count in sorted({count for _, count in runs}))
        print(f"| {name.replace('_', ' ')} | {statistics.median(times):,.1f} ms | {min(times):,.1f} ms "
              f"| {max(times):,.1f} ms | {items} |")
    if len(counts) != 1:
        print("\n**The ways did not find the same number of items, so their times cannot be compared.**")


def main():
    options = argparse.ArgumentParser(description=__doc__)
    options.add_argument("--files", type=int, default=50_000)
    files = options.parse_args().files
    os.chdir(ROOT)
    run("cargo", "build", "--locked", "--release", "--features", "benchmark", "--bin", "ferrum-compare")
    target = Path(os.environ.get("CARGO_TARGET_DIR", "target"))
    ferrum, apple = target / "release/ferrum-compare", target / "compare-apple"
    run("swiftc", "-O", "scripts/compare/apple.swift", "-o", apple)
    print(f"macOS {platform.mac_ver()[0]}, {run('sysctl', '-n', 'machdep.cpu.brand_string').strip()}, "
          f"{int(run('sysctl', '-n', 'hw.memsize')) >> 30} GB, load {os.getloadavg()[0]:.1f}, "
          f"{RUNS} runs each in turn")
    chance = random.Random(42)
    folder = Path(tempfile.mkdtemp(prefix="ferrum-compare-", dir=Path.home()))
    try:
        flat, tree = folder / "flat", folder / "tree"
        flat.mkdir()
        order = list(range(files))
        chance.shuffle(order)
        for item in order:
            (flat / f"{chance.choice(WORDS)} {item}.{chance.choice(ENDINGS)}").touch()
        report(f"Read and sort the names of {files:,} files in one folder", turns(
            Ferrum=lambda: timed(ferrum, "names", flat)[0],
            FileManager=lambda: timed(apple, "names", flat)[0]))
        report(f"The same with sizes and dates, sorted by size", turns(
            Ferrum=lambda: timed(ferrum, "details", flat)[0],
            FileManager=lambda: timed(apple, "details", flat)[0]))
        shutil.rmtree(flat)

        start = time.perf_counter()
        for item in order:
            inside = tree / f"{WORDS[item % 8]}s {item % 500 // 20}" / f"part {item % 500}"
            inside.mkdir(parents=True, exist_ok=True)
            (inside / f"{chance.choice(WORDS)} {item}.{chance.choice(ENDINGS)}").touch()
        made = time.perf_counter()
        known, problem = 0, stalled()
        while not problem and known < files and time.perf_counter() - made < PATIENCE:
            time.sleep(0.5)
            known = spotlight(tree, 'kMDItemContentTypeTree == "public.data"')[1]
        waited = time.perf_counter() - made
        print(f"\n### Get to know {files:,} new files in {sum(1 for _ in tree.rglob('*') if _.is_dir()):,} folders\n")
        if problem:
            print(f"Spotlight does not index new files on this Mac now (`{problem}`), so it is left out.")
        elif known >= files:
            print(f"Spotlight knew all of them {waited:.1f} s after the last one was made "
                  f"(making them took {made - start:.1f} s, and it can start during that).")
        else:
            print(f"Spotlight knew {known:,} of them after {waited:.0f} s.")

        # `report 1` and the like are in few names, `.pdf` is at the end of many.
        first, later = [], {"name": [], "ending": []}
        for _ in range(RUNS):
            read, name, ending = timed(ferrum, "search", tree, "nothing has this name", "report 1", ".pdf")
            first.append(read)
            later["name"].append(name)
            later["ending"].append(ending)
        print(f"\nFerrum reads all of it when a search starts: {statistics.median(ms for ms, _ in first):,.0f} ms "
              f"({min(ms for ms, _ in first):,.0f} to {max(ms for ms, _ in first):,.0f}).")
        for title, key, question, test in [
            ("Find a name (`report 1`)", "name", 'kMDItemFSName == "*report 1*"cd', ["-iname", "*report 1*"]),
            ("Find every PDF (`.pdf`)", "ending", 'kMDItemFSName == "*.pdf"cd', ["-iname", "*.pdf"]),
        ]:
            others = {"find": lambda: walk(tree, *test)}
            if known >= files:
                others["Spotlight"] = lambda: spotlight(tree, question)
            others = turns(**others)
            both = [(a[0] + b[0], b[1]) for a, b in zip(first, later[key])]
            report(title, {"Ferrum, first search": both, "Ferrum, next search": later[key], **others})

        print("\n### Notice a new file while a search is open\n\n| | Median | Fastest | Slowest |\n| --- | ---: | ---: | ---: |")
        news = {"Ferrum": []} | ({"Spotlight": []} if known >= files else {})
        for number in range(5):
            news["Ferrum"].append(timed(ferrum, "fresh", tree, f"fresh ferrum {number}")[0][0])
            if "Spotlight" not in news:
                continue
            name = f"fresh spotlight {number}"
            (tree / f"{name}.txt").touch()
            start = time.perf_counter()
            while spotlight(tree, f'kMDItemFSName == "*{name}*"cd')[1] == 0:
                if time.perf_counter() - start > 20:
                    break
                time.sleep(0.02)
            news["Spotlight"].append((time.perf_counter() - start) * 1000)
        for name, times in news.items():
            print(f"| {name} | {statistics.median(times):,.0f} ms | {min(times):,.0f} ms | {max(times):,.0f} ms |")
    finally:
        shutil.rmtree(folder, ignore_errors=True)
        if folder.exists():
            print(f"Could not remove {folder}", file=sys.stderr)


main()
