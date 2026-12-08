"""Retain host pressure observations and the guarded runner's exit status."""
import argparse
import json
from pathlib import Path
import platform
import re
import shutil
import subprocess
import time


def output(*command):
    return subprocess.check_output(command, text=True, timeout=5).strip()


def sample():
    exchange = output("sysctl", "-n", "vm.swapusage")
    used = re.search(r"used = ([0-9.]+)M", exchange)
    if not used:
        raise ValueError(exchange)
    vm = output("vm_stat")
    page_bytes = int(re.search(r"page size of (\d+) bytes", vm)[1])
    reclaimable = sum(int(re.search(rf"^Pages {name}:\s+(\d+)\.", vm, re.M)[1])
                      for name in ("free", "inactive", "speculative"))
    return {"timestamp_ns": time.time_ns(), "free_bytes": shutil.disk_usage("/tmp").free,
            "swap_used_mib": float(used[1]), "free_inactive_speculative_bytes": reclaimable * page_bytes,
            "load": [float(value) for value in output("sysctl", "-n", "vm.loadavg").strip("{} ").split()]}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("command", nargs=argparse.REMAINDER)
    opts = parser.parse_args()
    command = opts.command[1:] if opts.command[:1] == ["--"] else opts.command
    if not command:
        parser.error("a guarded runner command is required")
    opts.out.mkdir()
    before = sample()
    limits = {"free_bytes": 50 * 1024**3, "reclaimable_bytes": 1024**3, "swap_growth_mib": 128}
    (opts.out / "host-preflight.json").write_text(json.dumps(
        {"preflight": before, "limits": limits, "host": platform.node(), "version": platform.platform()}, indent=2
    ) + "\n")
    if before["free_bytes"] < limits["free_bytes"] or before["free_inactive_speculative_bytes"] < limits["reclaimable_bytes"]:
        raise SystemExit("host resource preflight refused the run")
    reasons = set()
    with (opts.out / "host-telemetry.jsonl").open("w") as telemetry, (opts.out / "runner.log").open("w") as log:
        process = subprocess.Popen(command, stdout=log, stderr=subprocess.STDOUT)
        try:
            while True:
                try:
                    entry = sample()
                    telemetry.write(json.dumps(entry) + "\n")
                    telemetry.flush()
                    if entry["free_bytes"] < limits["free_bytes"]:
                        reasons.add("host disk free fell below 50 GiB")
                    if entry["free_inactive_speculative_bytes"] < limits["reclaimable_bytes"]:
                        reasons.add("host free, inactive and speculative pages fell below 1 GiB")
                    if entry["swap_used_mib"] - before["swap_used_mib"] > limits["swap_growth_mib"]:
                        reasons.add("host swap allocation grew more than 128 MiB")
                except (OSError, ValueError, TypeError, subprocess.SubprocessError) as error:
                    reasons.add(f"host telemetry failed: {error}")
                if process.poll() is not None:
                    break
                time.sleep(1)
        finally:
            if process.poll() is None:
                process.terminate()
                process.wait(timeout=20)
    record = {"runner_exit": process.returncode, "host_rejections": sorted(reasons)}
    (opts.out / "host-result.json").write_text(json.dumps(record, indent=2) + "\n")
    print(json.dumps(record))
    raise SystemExit(process.returncode or bool(reasons))


if __name__ == "__main__":
    main()
