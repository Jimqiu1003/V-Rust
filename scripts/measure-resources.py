"""Run local Windows V-Rust --benchmark in a private, never-activated desktop.
No stage windows, real audio, user profile changes or service connections.
Python 3.10+ x64, standard library. Use only trusted local builds. Recordings,
metrics, profiles, the run order and hashes are kept in a new output folder.
Only job members contribute to the reported CPU, thread and GPU metrics.
This does not simulate the hardware, audio endpoint or audience screen.
"""
import argparse
import ctypes as c
from ctypes import wintypes as w
import hashlib
import json
import os
from pathlib import Path
import re
import time
import uuid

if os.name != "nt" or c.sizeof(c.c_void_p) != 8:
    raise SystemExit("Run with 64-bit Python on Windows")

kernel = c.WinDLL("kernel32", use_last_error=True)
user = c.WinDLL("user32", use_last_error=True)
pdh = c.WinDLL("pdh", use_last_error=True)
H, P, D, W, S = w.HANDLE, c.c_void_p, w.DWORD, w.LPCWSTR, c.c_size_t
L = c.c_longlong


def api(lib, name, result, *args):
    fn = getattr(lib, name)
    fn.restype, fn.argtypes = result, args
    return fn


def check(value):
    if not value:
        raise c.WinError(c.get_last_error())
    return value


class Startup(c.Structure):
    _fields_ = [("size", D), ("reserved", W), ("desktop", W), ("title", W)] + [
        (name, D) for name in ("x", "y", "width", "height", "cx", "cy", "fill", "flags")
    ] + [("show", w.WORD), ("cb", w.WORD), ("data", P), ("stdin", H), ("stdout", H), ("stderr", H)]


class ProcessInfo(c.Structure):
    _fields_ = [("process", H), ("thread", H), ("pid", D), ("tid", D)]


class JobCpu(c.Structure):
    _fields_ = [(k, L) for k in ("user", "kernel", "u", "k")] + [
        (k, D) for k in ("faults", "total", "active", "terminated")
    ]


class JobMembers(c.Structure):
    _fields_ = [("n", D), ("count", D), ("ids", S * 128)]


class JobLimits(c.Structure):
    _fields_ = [("time", L * 2), ("flags", D), ("minws", S), ("maxws", S),
                ("maxprocess", D), ("affinity", S), ("priority", D), ("sched", D),
                ("io", c.c_ulonglong * 6), ("single", S), ("combined", S),
                ("peak_single", S), ("peak_tree", S)]


class Memory(c.Structure):
    _fields_ = [("cb", D), ("faults", D)] + [
        (k, S) for k in ("peak", "rss", "pp", "p", "pnp", "np", "pf", "ppf", "private")]


class ThreadEntry(c.Structure):
    _fields_ = [(s, D) for s in ("size", "cnt", "id", "pid", "base", "delta", "flags")]


create_desktop = api(user, "CreateDesktopW", H, W, W, P, D, D, P)
close_desktop = api(user, "CloseDesktop", w.BOOL, H)
close = api(kernel, "CloseHandle", w.BOOL, H)
create_job = api(kernel, "CreateJobObjectW", H, P, W)
assign = api(kernel, "AssignProcessToJobObject", w.BOOL, H, H)
query = api(kernel, "QueryInformationJobObject", w.BOOL, H, D, P, D, P)
spawn = api(kernel, "CreateProcessW", w.BOOL, W, w.LPWSTR, P, P, w.BOOL, D, P, W, P, P)
set_affinity = api(kernel, "SetProcessAffinityMask", w.BOOL, H, S)
resume = api(kernel, "ResumeThread", D, H)
wait = api(kernel, "WaitForSingleObject", D, H, D)
shutdown = api(kernel, "TerminateJobObject", w.BOOL, H, w.UINT)
shutdown_own = api(kernel, "TerminateProcess", w.BOOL, H, w.UINT)
exitcode = api(kernel, "GetExitCodeProcess", w.BOOL, H, P)
open_process = api(kernel, "OpenProcess", H, D, w.BOOL, D)
get_memory = api(kernel, "K32GetProcessMemoryInfo", w.BOOL, H, P, D)
thread_snapshot = api(kernel, "CreateToolhelp32Snapshot", H, D, D)
thread_first = api(kernel, "Thread32First", w.BOOL, H, P)
thread_next = api(kernel, "Thread32Next", w.BOOL, H, P)
read_times = api(kernel, "GetProcessTimes", w.BOOL, H, P, P, P, P)
thread_times = api(kernel, "GetThreadTimes", w.BOOL, H, P, P, P, P)
start_query = api(pdh, "PdhOpenQueryW", D, W, S, P)
new_counter = api(pdh, "PdhAddEnglishCounterW", D, H, W, S, P)
collect = api(pdh, "PdhCollectQueryData", D, H)
array = api(pdh, "PdhGetFormattedCounterArrayW", D, H, D, P, P, P)
end_query = api(pdh, "PdhCloseQuery", D, H)


class Value(c.Structure):
    _fields_ = [("name", W), ("status", D), ("value", c.c_double)]


class Counters:
    def __init__(self):
        self.q = H()
        self.errors = []
        self.counters = {}
        if start_query(None, 0, c.byref(self.q)):
            self.errors.append("PDH unavailable")
            return
        for key, path in {
            "dedicated": r"\GPU Process Memory(*)\Dedicated Usage",
            "shared": r"\GPU Process Memory(*)\Shared Usage",
            "engines": r"\GPU Engine(*)\Utilization Percentage",
        }.items():
            counter = H()
            rc = new_counter(self.q, path, 0, c.byref(counter))
            if not rc:
                self.counters[key] = counter
            else:
                self.errors.append(f"{key}: {rc:x}")
        collect(self.q)

    def sample(self, ids):
        data = {}
        if not self.q or collect(self.q):
            return data
        for key, handle in self.counters.items():
            size, count = D(), D()
            if array(handle, 0x200 | 0x8000, c.byref(size), c.byref(count), None) != 0x800007D2:
                continue
            buf = c.create_string_buffer(size.value)
            if array(handle, 0x200 | 0x8000, c.byref(size), c.byref(count), buf):
                continue
            for row in c.cast(buf, c.POINTER(Value * count.value)).contents:
                match = re.match(r"pid_(\d+)_", row.name, re.I)
                if row.status not in (0, 1) or not match or int(match[1]) not in ids:
                    continue
                name = key if key != "engines" else "gpu_" + row.name.split("engtype_")[-1].split("#")[0]
                data[name] = data.get(name, 0) + row.value
        return data

    def close(self):
        if self.q:
            end_query(self.q)


def info(job, key, typ):
    result = typ()
    check(query(job, key, c.byref(result), c.sizeof(result), None))
    return result


def snapshot(job, pid, counters):
    members = info(job, 3, JobMembers)
    ids = set(members.ids[:members.count])
    r = {"rss": 0, "private": 0, "threads": 0, "root_threads": 0, "processes": len(ids)}
    cpu = info(job, 1, JobCpu)
    r["cpu"] = (cpu.user + cpu.kernel) * 1e-7
    for member in ids:
        h = open_process(0x1000 | 0x10, False, member)
        if not h:
            continue
        m = Memory()
        m.cb = c.sizeof(m)
        if get_memory(h, c.byref(m), c.sizeof(m)):
            r["rss"] += m.rss
            r["private"] += m.private
            if member == pid:
                r["root_private"] = m.private
                r["root_rss"] = m.rss
        close(h)
    threads = thread_snapshot(4, 0)
    if threads and threads != H(-1).value:
        item = ThreadEntry()
        item.size = c.sizeof(item)
        valid = thread_first(threads, c.byref(item))
        while valid:
            if item.pid in ids:
                r["threads"] += 1
                r["root_threads"] += int(item.pid == pid)
            valid = thread_next(threads, c.byref(item))
        close(threads)
    r.update(counters.sample(ids))
    return r


def hash_file(path):
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def primary_cpu(thread):
    start, end, system, usertime = L(), L(), L(), L()
    check(thread_times(thread, c.byref(start), c.byref(end), c.byref(system), c.byref(usertime)))
    return (system.value + usertime.value) * 1e-7


system_times = api(kernel, "GetSystemTimes", w.BOOL, P, P, P)
power_status = api(kernel, "GetSystemPowerStatus", w.BOOL, P)


def host_times():
    # Aggregate counters only. Do not open or enumerate unrelated processes.
    idle, system, usertime = L(), L(), L()
    check(system_times(c.byref(idle), c.byref(system), c.byref(usertime)))
    return idle.value, system.value + usertime.value


def host_load(start, end):
    total = end[1] - start[1]
    return round(100 * (1 - (end[0] - start[0]) / total), 2) if total > 0 else None


def on_ac():
    status = (c.c_ubyte * 12)()
    if power_status(c.byref(status)) and status[0] in (0, 1):
        return bool(status[0])
    return None


def run(exe, fixture, work, args, rgba):
    work.mkdir(parents=True, exist_ok=False)
    ui = work / "profile" / "V-Rust"
    ui.mkdir(parents=True)
    ui.joinpath("ui.json").write_text(json.dumps({
        "master_device": "VRUST-BENCH-no-monitor", "decode": args.decode, "lang": "zh",
        "low_end": False,
    }), encoding="utf-8")
    target = work / "report.json"
    env = {k: v for k, v in os.environ.items() if not k.upper().startswith("VRUST_")}
    env.update({
        "APPDATA": str(ui.parent), "LOCALAPPDATA": str(ui.parent),
        "TEMP": str(work), "TMP": str(work),
        "VRUST_NO_IMPORT_CACHE": "1", "VRUST_GPU": args.gpu,
        "VRUST_SIZE": "1340x810", "VRUST_CORES": str(args.cores),
        "VRUST_BENCH_RESULT": str(target), "VRUST_BENCH_HEIGHT": "1080",
        "VRUST_BENCH_FPS": str(args.fps) + "/1", "VRUST_BENCH_SECONDS": str(args.seconds),
        "VRUST_BENCH_MEDIA": str(fixture),
        "VRUST_BENCH_KEEP_RECORDING": "1",
        "VRUST_BENCH_PLAYBACK_ONLY": "0" if args.record else "1",
    })
    if rgba:
        env["VRUST_RECORD_RGBA"] = "1"
    block = c.create_unicode_buffer("\0".join(f"{k}={v}" for k,v in sorted(env.items())) + "\0\0")
    name = "VrustBench" + uuid.uuid4().hex
    desktop = check(create_desktop(name, None, None, 0, 0x1ff, None))
    job = check(create_job(None, None))
    startup = Startup()
    startup.size, startup.desktop, startup.flags, startup.show = c.sizeof(startup), name, 1, 0
    pi = ProcessInfo()
    owned = False
    counters = Counters()
    rows = []
    try:
        command = c.create_unicode_buffer(f'"{exe}" --benchmark')
        check(spawn(str(exe), command, None, None, False, 0x08000404, block, str(work),
                    c.byref(startup), c.byref(pi)))
        check(assign(job, pi.process))
        owned = True
        if args.mask:
            check(set_affinity(pi.process, args.mask))
        before = host_times()
        ac_start = on_ac()
        t0 = time.perf_counter()
        if resume(pi.thread) == 0xffffffff:
            raise c.WinError(c.get_last_error())
        while True:
            status = wait(pi.process, 120)
            if status == 0:
                break
            if status != 258:  # WAIT_TIMEOUT
                raise c.WinError(c.get_last_error())
            elapsed = time.perf_counter() - t0
            if elapsed > args.seconds + 80:
                raise RuntimeError("Local benchmark timed out")
            rows.append({"s": round(elapsed, 4), "main_cpu": primary_cpu(pi.thread),
                         **snapshot(job, pi.pid, counters)})
        wall = time.perf_counter()-t0
        host = host_load(before, host_times())
        ac_end = on_ac()
        rc = D()
        check(exitcode(pi.process, c.byref(rc)))
        # Let the application's own children complete cleanup.
        for _ in range(30):
            cpu = info(job, 1, JobCpu)
            if cpu.active == 0:
                break
            time.sleep(.05)
        limits = info(job, 9, JobLimits)
        start, end, system, usertime = L(), L(), L(), L()
        check(read_times(pi.process, c.byref(start), c.byref(end), c.byref(system), c.byref(usertime)))
        report = json.loads(target.read_text(encoding="utf-8")) if target.is_file() else {}
        data = dict(
            exit=rc.value, seconds=wall, pid=pi.pid, process_count=cpu.total,
            main_cpu_s=round(primary_cpu(pi.thread), 6), remaining_processes=cpu.active,
            root_cpu_s=round((system.value+usertime.value)*1e-7,5),
            tree_cpu_s=round((cpu.kernel+cpu.user)*1e-7,5), peak_tree_private=limits.peak_tree,
            host_cpu_percent=host, ac_start=ac_start, ac_end=ac_end,
            counter_errors=counters.errors, rows=rows,
        )
        (work/"metrics.json").write_text(json.dumps(data,indent=1),encoding="utf-8")
        if rc.value or not report.get("render",{}).get("adapter") or report.get("submitted",0)==0:
            raise RuntimeError(f"Invalid benchmark exit {rc.value}, see {work}")
        if report.get("decode_policy") != args.decode or report.get("low_end"):
            raise RuntimeError("The actual decode policy did not match the test configuration")
        if bool(report.get("playback_only")) == args.record or abs(report["seconds"] - args.seconds) > .01:
            raise RuntimeError("Wrong recording mode or duration")
        if args.record and "recording" in report:
            if not report["recording"]:
                raise RuntimeError(f'No completed recording: {report.get("encoder_result") or "see report.json"}')
            if not report["recording"].get("audio",{}).get("software"):
                raise RuntimeError("Silent clock missing for disconnected monitor")
        if rgba and report["render"].get("nv12_readbacks"):
            raise RuntimeError("Forced RGBA recording unexpectedly used packed readback")
        top = lambda k: round(max((r.get(k,0) for r in rows),default=0)/1048576,1)
        print(work.name, report["version"], report["render"]["adapter"],
              report.get("frame_size"),report.get("decode_policy"),report.get("gpu_video"),
              "read/submitted/drop",report["frames_read"], report["submitted"], report["dropped"],
              "tree CPU/peak private/root RSS/dedicated/shared",round(data["tree_cpu_s"],2),
              round(limits.peak_tree/1048576,1),top("root_rss"),top("dedicated"),top("shared"),
              "samples",len(rows),"host CPU %",host,"counter errors",counters.errors,flush=True)
    finally:
        if owned:
            if info(job,1,JobCpu).active:
                shutdown(job, 1)
        elif pi.process:
            shutdown_own(pi.process,1)
        for handle in (pi.process,pi.thread,job):
            if handle:
                close(handle)
        counters.close()
        close_desktop(desktop)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--old", required=True, type=Path)
    ap.add_argument("--new", type=Path)
    ap.add_argument("--work", required=True, type=Path)
    ap.add_argument("--media", type=Path, required=True)
    ap.add_argument("--order", default="ABBAAB")
    ap.add_argument("--mask", type=lambda n:int(n,0), default=0x55)
    ap.add_argument("--cores", type=int, default=4)
    ap.add_argument("--gpu", choices=("high","system"), default="high")
    ap.add_argument("--decode", choices=("Auto","Software","Hardware"), default="Auto")
    ap.add_argument("--record", action="store_true")
    ap.add_argument("--rgba-a", action="store_true",
                    help="Force RGBA on A to isolate readback on identical V-Rust executables")
    ap.add_argument("--seconds", type=int, default=10, choices=range(2,61))
    ap.add_argument("--fps", type=int, default=30, choices=(25,30,50,60))
    args = ap.parse_args()
    if args.mask < 0 or args.mask.bit_length() > 64 or not (1 <= args.cores <= 64):
        ap.error("Use a valid processor mask and thread budget")
    if args.rgba_a and not args.record:
        ap.error("--rgba-a requires --record")
    media = args.media.resolve(strict=True)
    work = args.work.resolve()
    order = args.order
    if not re.fullmatch("[AB]+", order):
        ap.error("Use A for old, B for new")
    files = {"A":args.old, "B":args.new}
    if any(not files[k] or not files[k].is_file() for k in order):
        ap.error("Missing executable")
    work.mkdir(exist_ok=False,parents=True)
    config = dict(vars(args))
    config["sha256"] = {k: hash_file(files[k]) for k in set(order)}
    config["sha256"]["media"] = hash_file(media)
    (work/"config.json").write_text(json.dumps(config,default=str,indent=2),encoding="utf-8")
    counts = {"A":0,"B":0}
    for key in order:
        counts[key] += 1
        run(files[key].resolve(), media, work/(key+str(counts[key])), args, args.rgba_a and key == "A")
        time.sleep(.7)


if __name__ == "__main__":
    main()
