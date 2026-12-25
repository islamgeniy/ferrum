"""Run the macOS release benchmark against a fresh, disposable directory."""
import os
from pathlib import Path
import random
import re
import signal
import subprocess
import tempfile

LIMIT = 60  # Seconds. A normal run scrolls for about 6.

root = Path(__file__).resolve().parents[1]
os.chdir(root)
subprocess.run(["cargo", "build", "--locked", "--release", "--features", "benchmark",
                "--bin", "ferrum-gui"], check=True)
exe = Path(os.environ.get("CARGO_TARGET_DIR", "target")) / "release/ferrum-gui"
subprocess.run(["sysctl", "hw.model", "machdep.cpu.brand_string", "hw.memsize"], check=True)
subprocess.run(["sw_vers"], check=True)
with tempfile.TemporaryDirectory(prefix="ferrum-bench-") as folder:
    order = list(range(100_000))
    random.Random(42).shuffle(order)
    for item in order:
        (Path(folder) / f"entry-{item:06}.txt").touch(exist_ok=False)
    # A new process for the first pass, then an in-process refresh.
    # Its own process group, so a timeout also stops the app under `time`.
    process = subprocess.Popen(["/usr/bin/time", "-l", exe, folder],
                               env=dict(os.environ, FERRUM_BENCH="1"),
                               stderr=subprocess.PIPE, text=True, start_new_session=True)
    try:
        _, log = process.communicate(timeout=LIMIT)
    except subprocess.TimeoutExpired:
        os.killpg(process.pid, signal.SIGKILL)
        _, log = process.communicate()
        print(log)
        raise SystemExit(f"No result after {LIMIT} s. Unlock the Mac and keep the Ferrum window uncovered.")
    print(log)
    if process.returncode:
        raise SystemExit(f"Ferrum exited with status {process.returncode}")
    if "phase=warm" not in log:
        raise SystemExit("Benchmark interrupted before the warm pass completed")
    if any(int(gaps) for gaps in re.findall(r"hidden_gaps=(\d+)", log)):
        print("The window was covered during this run. Those pauses are excluded from the frame times.")
