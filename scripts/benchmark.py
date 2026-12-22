"""Run the macOS release benchmark against a fresh, disposable directory."""
import os
from pathlib import Path
import random
import subprocess
import tempfile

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
    result = subprocess.run(["/usr/bin/time", "-l", exe, folder],
                            env=dict(os.environ, FERRUM_BENCH="1"),
                            stderr=subprocess.PIPE, text=True, check=False)
    print(result.stderr)
    result.check_returncode()
    if "phase=warm" not in result.stderr:
        raise SystemExit("Benchmark interrupted before the warm pass completed")
