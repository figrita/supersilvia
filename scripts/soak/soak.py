#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Run a project as an installation for a long time, and say whether it stayed well.

    python3 scripts/soak/soak.py friday/                        seven days, a reading a minute
    python3 scripts/soak/soak.py friday/ --hours 24 --kills 50  a day, then the show killed 50 times
    python3 scripts/soak/soak.py --judge soak.csv               the verdict on a file already written

It starts `supersilvia --kiosk` itself, on the screen it is run from, and writes one line a reading
into a CSV file as it goes, so a power cut loses nothing but the verdict, which --judge gives. Ctrl+C
ends it early with a verdict on what there is. Linux and Windows. It needs Python 3.9 and nothing
else; on Windows it asks PowerShell, which comes with it.

WHAT IT READS, of the keeper and of the show, which are two processes:
  rss       memory in RAM, MB, what is shared with other programs counted whole
  own       memory that is the process's alone, MB: PSS and what is swapped out on Linux, private
            bytes on Windows. This is the one that is judged
  gpu       GPU memory, MB: from /proc/PID/fdinfo on Linux, which the open drivers fill in and
            NVIDIA's own does not, and from the GPU's performance counters on Windows. Empty where
            the system does not say
  files     open files on Linux, open handles on Windows
  threads
And from kiosk.log, how often the show was started, and how often it fell: went down, or stopped
answering, by no kill of this script's.

THE RULE. A show that is started again begins from nothing, so each stretch between two starts is
judged alone. Its first hour (--settle) is left out. What is left is cut in four, and the median of
the last quarter may be above the median of the first by no more than:
  own, gpu  32 MB, or 3 % where that is more
  files     16
  threads   4
A stretch with fewer than 20 readings after its first hour is not judged. The soak PASSES if at least
one stretch of the show and the keeper's own were judged and every one was flat, the show was never
started again but for a kill of ours or the daily restart, and it came back from every kill. If nothing
failed and too little was judged, it says so, and that is no pass.

It leaves with 0 for a pass, 1 for a fail, 2 for too little to say, and 3 where it could not run.
"""

import argparse
import csv
import json
import os
import shutil
import signal
import statistics
import subprocess
import sys
import time
from datetime import datetime
from pathlib import Path

WINDOWS = sys.platform == "win32"
MEASURES = ("rss", "own", "gpu", "files", "threads")
WHOSE = ("keeper", "show")
COLUMNS = ["time", "seconds", "event", "starts", "fell", "show_pid"] + [
    f"{who}_{what}" for who in WHOSE for what in MEASURES
]
# What each may grow by: so much, or a share of what it was where that is more.
ALLOWED = {"own": (32, 0.03), "gpu": (32, 0.03), "files": (16, 0), "threads": (4, 0)}
FEWEST = 20
# The keeper waits up to a minute before it starts a show that keeps failing, and a show may take a
# while to start.
BACK_WITHIN = 180
# How long a show has to stay up to count as back.
STAYS = 20
MB = 1024 * 1024


# --- Linux: /proc


def stat_of(pid):
    """A process's parent and its state, or None where it is gone."""
    try:
        # The name is in brackets and may hold anything.
        rest = Path(f"/proc/{pid}/stat").read_text(errors="replace").rpartition(")")[2].split()
        return int(rest[1]), rest[0]
    except (OSError, IndexError, ValueError):
        return None


def linux_show(keeper):
    parents = {}
    for entry in os.listdir("/proc"):
        if entry.isdigit() and (stat := stat_of(entry)) and stat[1] != "Z":
            parents[int(entry)] = stat[0]
    family, found = {keeper}, []
    while True:
        more = {pid for pid, parent in parents.items() if parent in family} - family
        if not more:
            break
        family |= more
    for pid in family - {keeper}:
        try:
            words = Path(f"/proc/{pid}/cmdline").read_bytes().split(b"\0")
            if b"--kiosk-show" in words[:3]:
                found.append((linux_measure(pid)["rss"], pid))
        except (OSError, TypeError, KeyError):
            pass
    # An AppImage may have a small helper beside the program it holds.
    return max(found)[1] if found else None


def linux_measure(pid):
    sizes = {}
    for line in Path(f"/proc/{pid}/smaps_rollup").read_text().splitlines()[1:]:
        key, _, value = line.partition(":")
        sizes[key] = int(value.split()[0]) / 1024
    status = Path(f"/proc/{pid}/status").read_text()
    threads = next(line for line in status.splitlines() if line.startswith("Threads:"))
    return {
        "rss": sizes["Rss"],
        "own": sizes["Pss"] + sizes.get("SwapPss", 0),
        "gpu": linux_gpu(pid),
        "files": len(os.listdir(f"/proc/{pid}/fd")),
        "threads": int(threads.split()[1]),
    }


def linux_gpu(pid):
    """What the kernel says each of its GPU clients holds, each client once."""
    clients = {}
    folder = Path(f"/proc/{pid}/fdinfo")
    for entry in os.listdir(folder):
        try:
            text = (folder / entry).read_text()
        except OSError:
            continue
        fields = dict(line.split(":", 1) for line in text.splitlines() if ":" in line)
        if "drm-client-id" not in fields:
            continue
        client = (fields.get("drm-pdev", "").strip(), fields["drm-client-id"].strip())
        held = {}
        # Two spellings: the older one, `drm-memory-`, only where the newer is not there.
        for kind in ("drm-memory-", "drm-total-"):
            named = [key for key in fields if key.startswith(kind)]
            if named:
                held = {key: size_in_bytes(fields[key]) for key in named}
        if held:
            clients[client] = sum(held.values())
    return sum(clients.values()) / MB if clients else None


def size_in_bytes(text):
    number, *unit = text.split()
    return int(number) * {"KiB": 1024, "MiB": MB, "GiB": 1024 * MB}.get("".join(unit), 1)


# --- Windows: one PowerShell for everything a reading needs

POWERSHELL = r"""
$ErrorActionPreference = 'SilentlyContinue'
$all = Get-CimInstance Win32_Process
$show = $all | Where-Object { $_.ParentProcessId -eq KEEPER -and $_.CommandLine -match '--kiosk-show' } |
  Select-Object -First 1
$gpu = Get-CimInstance Win32_PerfFormattedData_GPUPerformanceCounters_GPUProcessMemory
$out = @{}
foreach ($one in @(@('keeper', KEEPER), @('show', $show.ProcessId))) {
  if (-not $one[1]) { continue }
  $p = Get-Process -Id $one[1]
  if (-not $p) { continue }
  $mine = @($gpu | Where-Object { $_.Name -like "pid_$($one[1])_*" })
  $held = $null
  if ($mine.Count) {
    $held = ($mine | Measure-Object DedicatedUsage -Sum).Sum + ($mine | Measure-Object SharedUsage -Sum).Sum
  }
  $out[$one[0]] = @{ pid = $p.Id; rss = $p.WorkingSet64; own = $p.PrivateMemorySize64
    gpu = $held; files = $p.HandleCount; threads = $p.Threads.Count }
}
$out | ConvertTo-Json -Depth 4
"""


def windows_look(keeper):
    script = POWERSHELL.replace("KEEPER", str(keeper))
    ran = subprocess.run(
        ["powershell", "-NoProfile", "-NonInteractive", "-Command", script],
        capture_output=True,
        text=True,
        timeout=60,
        creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
    )
    found = json.loads(ran.stdout or "{}")
    for one in found.values():
        for key in ("rss", "own", "gpu"):
            one[key] = None if one[key] is None else one[key] / MB
    return found


# --- either


def look(keeper):
    """The show's pid, and what each of the two holds."""
    if WINDOWS:
        try:
            found = windows_look(keeper)
        except (subprocess.TimeoutExpired, ValueError):
            return None, {}
        return found.get("show", {}).get("pid"), found
    show, found = linux_show(keeper), {}
    for who, pid in (("keeper", keeper), ("show", show)):
        try:
            if pid:
                found[who] = linux_measure(pid)
        except (OSError, KeyError, StopIteration):
            pass  # It went between the two looks.
    return show, found


def show_of(keeper):
    return look(keeper)[0] if WINDOWS else linux_show(keeper)


def kill(pid):
    if WINDOWS:
        subprocess.run(["taskkill", "/F", "/PID", str(pid)], capture_output=True, check=False)
    else:
        os.kill(pid, signal.SIGKILL)


def is_running(pid):
    if WINDOWS:
        listed = subprocess.run(
            ["tasklist", "/NH", "/FI", f"PID eq {pid}"], capture_output=True, text=True, check=False
        )
        return str(pid) in listed.stdout.split()
    stat = stat_of(pid)
    return stat is not None and stat[1] != "Z"


class KioskLog:
    """What the keeper adds to its log from here on."""

    def __init__(self):
        if WINDOWS:
            data = Path(os.environ["LOCALAPPDATA"])
        else:
            named = os.environ.get("XDG_DATA_HOME", "")
            data = Path(named) if named.startswith("/") else Path.home() / ".local/share"
        self.path = data / "supersilvia" / "logs" / "kiosk.log"
        self.at = self.path.stat().st_size if self.path.exists() else 0
        self.starts = self.failures = 0

    def read(self):
        try:
            size = self.path.stat().st_size
            text = b""
            if size < self.at:
                # It reached its size, and was begun again.
                text = self.path.with_name("kiosk-old.log").read_bytes()[self.at :]
                self.at = 0
            with self.path.open("rb") as log:
                log.seek(self.at)
                text += log.read()
                self.at = log.tell()
        except OSError:
            return
        for line in text.decode(errors="replace").splitlines():
            print(f"  kiosk.log: {line}", flush=True)
            self.starts += "the show has started" in line
            self.failures += (
                "the show ended:" in line
                or "stopped answering" in line
                or "could not be started" in line
            )


class Soak:
    def __init__(self, options):
        self.options = options
        self.log = KioskLog()
        self.begun = time.monotonic()
        self.killed = 0
        self.out = open(options.csv, "w", newline="", encoding="utf-8")
        self.rows = csv.DictWriter(self.out, COLUMNS)
        self.rows.writeheader()
        command = [options.app, "--kiosk"]
        if options.restart_at:
            command += ["--restart-at", options.restart_at]
        # Apart from this terminal, so that Ctrl+C is this script's alone.
        apart = (
            {"creationflags": subprocess.CREATE_NEW_PROCESS_GROUP}
            if WINDOWS
            else {"start_new_session": True}
        )
        self.keeper = subprocess.Popen(
            [*command, options.project], stdin=subprocess.DEVNULL, stderr=subprocess.DEVNULL, **apart
        )

    def record(self, event=""):
        self.log.read()
        show, found = look(self.keeper.pid)
        row = {
            "time": datetime.now().isoformat(timespec="seconds"),
            "seconds": round(time.monotonic() - self.begun),
            "event": event,
            "starts": self.log.starts,
            # The keeper may not have written of our last kill at this moment.
            "fell": max(0, self.log.failures - self.killed),
            "show_pid": show or "",
        }
        for who in WHOSE:
            for what in MEASURES:
                value = found.get(who, {}).get(what)
                row[f"{who}_{what}"] = "" if value is None else round(value, 1)
        self.rows.writerow(row)
        self.out.flush()
        os.fsync(self.out.fileno())
        said = [f"{what} {row[f'show_{what}']}" for what in MEASURES if row[f"show_{what}"] != ""]
        print(f"{row['time']} {event or 'reading'}: {', '.join(said) or 'no show'}", flush=True)

    def wait_for_show(self, other_than=None):
        """The pid of a show that has stayed up for STAYS seconds, and how long it took to come."""
        asked = time.monotonic()
        while time.monotonic() - asked < BACK_WITHIN:
            if self.keeper.poll() is not None:
                return None, None
            show = show_of(self.keeper.pid)
            if show and show != other_than:
                came = time.monotonic() - asked
                time.sleep(STAYS)
                if is_running(show):
                    return show, came
            time.sleep(0.5)
        return None, None

    def watch(self, seconds):
        until = time.monotonic() + seconds
        while (left := until - time.monotonic()) > 0:
            time.sleep(min(self.options.every, left))
            if self.keeper.poll() is not None:
                self.record("the keeper ended")
                return False
            self.record()
        return True

    def kill_shows(self, times):
        for n in range(1, times + 1):
            show = show_of(self.keeper.pid)
            if not show:
                self.record("not back")
                return
            kill(show)
            self.killed += 1
            back, took = self.wait_for_show(other_than=show)
            self.log.read()
            self.record("back" if back else "not back")
            print(f"kill {n} of {times}: " + (f"back after {took:.0f} s" if back else "NOT BACK"))
            if not back:
                return

    def stop(self):
        """End the keeper alone: the show goes by itself once it has."""
        show = show_of(self.keeper.pid)
        self.keeper.terminate()
        self.keeper.wait()
        until = time.monotonic() + 20
        while show and is_running(show) and time.monotonic() < until:
            time.sleep(0.2)
        self.log.read()
        self.out.close()
        if show and is_running(show):
            print("the show outlived its keeper, and was killed")
            kill(show)


def judge(path, settle):
    """The verdict on a CSV file, printed. 0, 1 or 2, as this script leaves with."""
    with open(path, newline="", encoding="utf-8") as file:
        rows = list(csv.DictReader(file))
    failed, judged, blind = [], set(), False

    def flat(who, name, stretch):
        begun = float(stretch[0]["seconds"])
        settled = [row for row in stretch if float(row["seconds"]) - begun >= settle]
        if len(settled) < FEWEST:
            print(f"{name}: {len(settled)} readings after its first {settle / 60:g} min: not judged")
            return
        nonlocal blind
        judged.add(who)
        quarter = len(settled) // 4
        for what, (most, share) in ALLOWED.items():
            first, last = (
                [float(v) for row in part if (v := row[f"{who}_{what}"]) != ""]
                for part in (settled[:quarter], settled[-quarter:])
            )
            if not first or not last:
                # The keeper has no GPU to hold any of.
                if who == "show" or what != "gpu":
                    blind = True
                    print(f"{name}: {what} was not measured")
                continue
            before, after = statistics.median(first), statistics.median(last)
            grew, allowed = after - before, max(most, share * before)
            verdict = "flat" if grew <= allowed else "GREW"
            print(
                f"{name}: {what} {before:.0f} to {after:.0f}, {grew:+.1f} of {allowed:.0f} allowed:"
                f" {verdict}"
            )
            if grew > allowed:
                failed.append(f"{name}: {what} grew")

    print(f"\n{path}: {len(rows)} readings")
    if rows:
        print(f"over {float(rows[-1]['seconds']) / 3600:.2f} hours")
        flat("keeper", "the keeper", rows)
        stretches = {}
        for row in rows:
            if row["show_pid"]:
                stretches.setdefault(row["show_pid"], []).append(row)
        for n, stretch in enumerate(stretches.values(), 1):
            flat("show", f"show {n} of {len(stretches)}", stretch)
    events = [row["event"] for row in rows]
    kills = sum(event in ("back", "not back") for event in events)
    if kills:
        print(f"killed {kills} times, back {events.count('back')} times")
    failed += [event for event in events if event in ("not back", "the keeper ended")]
    fell = max((int(row["fell"]) for row in rows), default=0)
    if fell:
        failed.append(f"the show went down by itself {fell} times")

    if failed:
        print("FAIL: " + "; ".join(failed))
        return 1
    if judged != set(WHOSE):
        print("TOO SHORT TO SAY: nothing went wrong, and not enough was measured to call it flat")
        return 2
    print("PASS" + (", but for what was not measured above" if blind else ""))
    if float(rows[-1]["seconds"]) < 24 * 3600:
        print("Less than a day: a slow leak would not have shown.")
    return 0


def main():
    words = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    words.add_argument("project", nargs="?", help="the project's folder")
    words.add_argument("--app", help="supersilvia, or its AppImage; found on the path otherwise")
    words.add_argument("--hours", type=float, default=168, help="how long to watch (168)")
    words.add_argument("--every", type=float, default=60, help="seconds between readings (60)")
    words.add_argument("--settle", type=float, default=60, help="minutes left out at the start (60)")
    words.add_argument("--kills", type=int, default=0, help="then kill the show so often (0)")
    words.add_argument("--restart-at", metavar="HH:MM", help="restart the show daily, as --kiosk does")
    words.add_argument("--csv", default="soak.csv", help="the file to write (soak.csv)")
    words.add_argument("--judge", metavar="CSV", help="run nothing, and give the verdict on a file")
    options = words.parse_args()
    if options.judge:
        return judge(options.judge, options.settle * 60)
    if not options.project:
        words.error("which project?")
    if not (WINDOWS or sys.platform.startswith("linux")):
        words.error("Linux and Windows only")
    built = Path(__file__).resolve().parents[2] / "target/release/supersilvia"
    options.app = options.app or shutil.which("supersilvia") or str(built)
    try:
        soak = Soak(options)
    except OSError as e:
        print(f"{options.app} could not be started: {e}; name it with --app", file=sys.stderr)
        return 3
    try:
        if soak.wait_for_show()[0] is None:
            print("the show did not start: see kiosk.log and supersilvia.log", file=sys.stderr)
            return 3
        soak.record("up")
        if soak.watch(options.hours * 3600):
            soak.kill_shows(options.kills)
    except KeyboardInterrupt:
        print("\nstopped early")
    finally:
        soak.stop()
    return judge(options.csv, options.settle * 60)


if __name__ == "__main__":
    sys.exit(main())
