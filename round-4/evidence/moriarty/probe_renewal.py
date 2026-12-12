#!/usr/bin/env python3
"""Bounded probes of guarded semaphore-slot renewal at the sealed head."""
import json
import os
import subprocess
import tempfile
from pathlib import Path

ROOT = Path.cwd()
CLI = str(ROOT / "bin" / "git-locks")


def run(env, *args):
    return subprocess.run([CLI, *args], env=env, text=True, capture_output=True, check=False)


def base_env(store):
    env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
    env.update(
        GIT_LOCKS_STORE=str(store),
        GIT_LOCKS_TEST_HOOKS="1",
        GIT_LOCKS_NOW="100",
    )
    return env


def state(env):
    return subprocess.check_output(
        ["git", "--git-dir=" + env["GIT_LOCKS_STORE"], "rev-parse", "refs/locks/state"],
        text=True,
    ).strip()


def blob(env, path):
    root = state(env)
    return subprocess.check_output(
        ["git", "--git-dir=" + env["GIT_LOCKS_STORE"], "cat-file", "blob", f"{root}:{path}"]
    ).decode()


def show_job(env, job="j"):
    result = run(env, "show", "--job", job)
    return result.returncode, result.stdout, result.stderr


def show_sem(env, name):
    result = run(env, "sem", "show", name)
    return json.loads(result.stdout) if result.returncode == 0 else {"error": result.stderr, "status": result.returncode}


def generation(env, name):
    return subprocess.check_output(
        ["git", "--git-dir=" + env["GIT_LOCKS_STORE"], "rev-parse", f"refs/locks/state:sem/{name}/gen"],
        text=True,
    ).strip()


def path_oid(env, path):
    # Path index entries are hashed; list tree names and blob ids.
    root = state(env)
    listing = subprocess.check_output(
        ["git", "--git-dir=" + env["GIT_LOCKS_STORE"], "ls-tree", "-r", root],
        text=True,
    )
    return listing


def report(name, **fields):
    print(json.dumps({"probe": name, **fields}, sort_keys=True))


def claim(env, job, path, ttl="20", holder="alice"):
    result = run(env, "claim", "--job", job, "--holder", holder, "--ttl", ttl, path)
    if result.returncode != 0:
        raise RuntimeError(f"claim failed: {result.stdout} {result.stderr}")
    return json.loads(result.stdout)


def create(env, name, capacity="2"):
    result = run(env, "sem", "create", name, "--capacity", capacity)
    if result.returncode != 0:
        raise RuntimeError(f"create failed: {result.stderr}")


def acquire(env, name, job, ttl="20", holder="alice"):
    result = run(env, "sem", "acquire", name, "--job", job, "--holder", holder, "--ttl", ttl)
    return result


def start_wrapper(env, extra):
    args = [CLI, "with", "--job", "j", "--holder", "alice", "--ttl", "20", *extra, "--", "sh", "-c", "echo ready; cat >/dev/null"]
    proc = subprocess.Popen(args, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    line = proc.stdout.readline()
    if line != "ready\n":
        err = proc.stderr.read() if proc.stderr else ""
        proc.kill()
        raise RuntimeError(f"wrapper did not become ready: {line!r} {err}")
    return proc


def stop_wrapper(proc):
    proc.communicate(timeout=10)


def probe_no_slot():
    with tempfile.TemporaryDirectory(prefix="bs560-") as tmp:
        env = base_env(Path(tmp) / "store.git")
        receipt = claim(env, "j", "x.md")
        env["GIT_LOCKS_NOW"] = "105"
        result = run(env, "extend", "--job", "j", "--ttl", "30", "--acquisition", receipt["acquisition"])
        body = json.loads(result.stdout) if result.stdout else None
        report(
            "no-slot-guarded",
            status=result.returncode,
            stdout=result.stdout,
            stderr=result.stderr,
            keys=sorted(body) if isinstance(body, dict) else None,
            has_semaphores=("semaphores" in body) if isinstance(body, dict) else None,
        )


def probe_unguarded_leaves_slots():
    with tempfile.TemporaryDirectory(prefix="bs560-") as tmp:
        env = base_env(Path(tmp) / "store.git")
        create(env, "cpu")
        proc = start_wrapper(env, ["--sem", "cpu", "x.md"])
        try:
            before = show_sem(env, "cpu")
            job_before = json.loads(show_job(env)[1])
            env["GIT_LOCKS_NOW"] = "105"
            result = run(env, "extend", "--job", "j", "--ttl", "30")
            after = show_sem(env, "cpu")
            job_after = json.loads(show_job(env)[1])
            report(
                "unguarded-leaves-slots",
                status=result.returncode,
                stdout=result.stdout,
                stderr=result.stderr,
                job_expires_before=job_before["expires"],
                job_expires_after=job_after["expires"],
                slot_expires_before=before["slots"][0]["expires"],
                slot_expires_after=after["slots"][0]["expires"],
                slot_acquisition_after=after["slots"][0]["acquisition"],
            )
        finally:
            stop_wrapper(proc)


def probe_other_job_slot():
    with tempfile.TemporaryDirectory(prefix="bs560-") as tmp:
        env = base_env(Path(tmp) / "store.git")
        create(env, "cpu", "4")
        create(env, "gpu", "2")
        proc = start_wrapper(env, ["--sem", "cpu", "x.md"])
        try:
            other = claim(env, "k", "k.md", holder="bob")
            acquired = acquire(env, "gpu", "k", holder="bob")
            gpu_before = show_sem(env, "gpu")
            cpu_before = show_sem(env, "cpu")
            acquisition = json.loads(show_job(env)[1])["acquisition"]
            env["GIT_LOCKS_NOW"] = "105"
            result = run(env, "extend", "--job", "j", "--ttl", "30", "--acquisition", acquisition)
            report(
                "other-job-slot-unchanged",
                status=result.returncode,
                stdout=result.stdout,
                stderr=result.stderr,
                other_claim=other["acquisition"],
                gpu_acquire_status=acquired.returncode,
                gpu_before=gpu_before["slots"],
                gpu_after=show_sem(env, "gpu")["slots"],
                cpu_before=cpu_before["slots"],
                cpu_after=show_sem(env, "cpu")["slots"],
                job_k=json.loads(show_job(env, "k")[1]),
            )
        finally:
            stop_wrapper(proc)


def probe_shorten():
    with tempfile.TemporaryDirectory(prefix="bs560-") as tmp:
        env = base_env(Path(tmp) / "store.git")
        create(env, "cpu")
        proc = start_wrapper(env, ["--sem", "cpu*2", "x.md"])
        try:
            acquisition = json.loads(show_job(env)[1])["acquisition"]
            before_job = json.loads(show_job(env)[1])
            before_slot = show_sem(env, "cpu")["slots"][0]
            gen_before = generation(env, "cpu")
            env["GIT_LOCKS_NOW"] = "105"
            result = run(env, "extend", "--job", "j", "--ttl", "3", "--acquisition", acquisition)
            after_job = json.loads(show_job(env)[1])
            after_slot = show_sem(env, "cpu")["slots"][0]
            report(
                "ttl-shorten",
                status=result.returncode,
                stdout=result.stdout,
                job_expires_before=before_job["expires"],
                job_expires_after=after_job["expires"],
                slot_expires_before=before_slot["expires"],
                slot_expires_after=after_slot["expires"],
                slot_count=after_slot.get("count", 1),
                slot_acquisition=after_slot["acquisition"],
                generation_changed=generation(env, "cpu") != gen_before,
                slot_blob=blob(env, "sem/cpu/slots/j"),
            )
        finally:
            stop_wrapper(proc)


def probe_expiry_equality():
    with tempfile.TemporaryDirectory(prefix="bs560-") as tmp:
        env = base_env(Path(tmp) / "store.git")
        create(env, "cpu")
        proc = start_wrapper(env, ["--sem", "cpu", "x.md"])
        try:
            acquisition = json.loads(show_job(env)[1])["acquisition"]
            refreshed = acquire(env, "cpu", "j", ttl="1")
            slot = json.loads(refreshed.stdout)
            before = state(env)
            env["GIT_LOCKS_NOW"] = str(slot["expires"])
            result = run(env, "extend", "--job", "j", "--ttl", "30", "--acquisition", acquisition)
            report(
                "expiry-equality",
                refresh_status=refreshed.returncode,
                slot_expires=slot["expires"],
                slot_acquisition=slot["acquisition"],
                job_acquisition=acquisition,
                clock=env["GIT_LOCKS_NOW"],
                status=result.returncode,
                stdout=result.stdout,
                stderr=result.stderr,
                root_unchanged=state(env) == before,
                job_expires=json.loads(show_job(env)[1])["expires"],
            )
        finally:
            stop_wrapper(proc)


def probe_refusal_order(expired_name, superseded_name, label):
    with tempfile.TemporaryDirectory(prefix="bs560-") as tmp:
        env = base_env(Path(tmp) / "store.git")
        create(env, expired_name)
        create(env, superseded_name)
        proc = start_wrapper(env, ["--sem", expired_name, "--sem", superseded_name, "x.md"])
        try:
            acquisition = json.loads(show_job(env)[1])["acquisition"]
            refreshed = acquire(env, expired_name, "j", ttl="1")
            released = run(env, "sem", "release", superseded_name, "--job", "j")
            replacement = acquire(env, superseded_name, "j")
            before = state(env)
            env["GIT_LOCKS_NOW"] = "106"
            result = run(env, "extend", "--job", "j", "--ttl", "30", "--acquisition", acquisition)
            report(
                label,
                expired_name=expired_name,
                superseded_name=superseded_name,
                refresh=json.loads(refreshed.stdout) if refreshed.returncode == 0 else refreshed.stderr,
                release_status=released.returncode,
                replacement_acquisition=json.loads(replacement.stdout)["acquisition"] if replacement.returncode == 0 else replacement.stderr,
                status=result.returncode,
                stdout=result.stdout,
                stderr=result.stderr,
                root_unchanged=state(env) == before,
            )
        finally:
            # superseded replacement may make cleanup report lost
            try:
                stop_wrapper(proc)
            except Exception as error:
                report(label + "-cleanup", error=str(error))


def probe_separate_acquire():
    with tempfile.TemporaryDirectory(prefix="bs560-") as tmp:
        env = base_env(Path(tmp) / "store.git")
        receipt = claim(env, "j", "x.md")
        create(env, "cpu")
        acquired = acquire(env, "cpu", "j")
        slot = json.loads(acquired.stdout)
        before = state(env)
        job_before = json.loads(show_job(env)[1])
        env["GIT_LOCKS_NOW"] = "105"
        result = run(env, "extend", "--job", "j", "--ttl", "30", "--acquisition", receipt["acquisition"])
        job_after = json.loads(show_job(env)[1])
        report(
            "separate-sem-acquire",
            job_acquisition=receipt["acquisition"],
            slot_acquisition=slot["acquisition"],
            acquisitions_differ=slot["acquisition"] != receipt["acquisition"],
            status=result.returncode,
            stdout=result.stdout,
            stderr=result.stderr,
            root_unchanged=state(env) == before,
            job_expires_before=job_before["expires"],
            job_expires_after=job_after["expires"],
            slot_after=show_sem(env, "cpu")["slots"],
        )
        unguarded = run(env, "extend", "--job", "j", "--ttl", "30")
        report(
            "separate-sem-acquire-unguarded",
            status=unguarded.returncode,
            stdout=unguarded.stdout,
            stderr=unguarded.stderr,
            job_expires=json.loads(show_job(env)[1])["expires"],
            slot_after=show_sem(env, "cpu")["slots"],
        )


def probe_leftover_expired_reuse():
    with tempfile.TemporaryDirectory(prefix="bs560-") as tmp:
        env = base_env(Path(tmp) / "store.git")
        first = claim(env, "j", "x.md", ttl="20")
        create(env, "cpu")
        acquired = acquire(env, "cpu", "j", ttl="1")
        released = run(env, "release", "--job", "j", "--acquisition", first["acquisition"])
        env["GIT_LOCKS_NOW"] = "102"
        second = claim(env, "j", "y.md", ttl="20", holder="bob")
        before = state(env)
        listing = path_oid(env, "y.md")
        result = run(env, "extend", "--job", "j", "--ttl", "30", "--acquisition", second["acquisition"])
        report(
            "leftover-expired-slot-reuse",
            first_acquisition=first["acquisition"],
            slot=json.loads(acquired.stdout),
            release_status=released.returncode,
            release_stdout=released.stdout,
            second_acquisition=second["acquisition"],
            status=result.returncode,
            stdout=result.stdout,
            stderr=result.stderr,
            root_unchanged=state(env) == before,
            job=json.loads(show_job(env)[1]),
            tree=listing,
        )
        unguarded = run(env, "extend", "--job", "j", "--ttl", "30")
        report(
            "leftover-expired-slot-reuse-unguarded",
            status=unguarded.returncode,
            stdout=unguarded.stdout,
            stderr=unguarded.stderr,
            job_expires=json.loads(show_job(env)[1])["expires"],
        )


def probe_leftover_live_reuse():
    with tempfile.TemporaryDirectory(prefix="bs560-") as tmp:
        env = base_env(Path(tmp) / "store.git")
        first = claim(env, "j", "x.md", ttl="20")
        create(env, "cpu")
        acquired = acquire(env, "cpu", "j", ttl="20")
        released = run(env, "release", "--job", "j", "--acquisition", first["acquisition"])
        second = claim(env, "j", "y.md", ttl="20", holder="bob")
        before = state(env)
        result = run(env, "extend", "--job", "j", "--ttl", "30", "--acquisition", second["acquisition"])
        report(
            "leftover-live-slot-reuse",
            slot=json.loads(acquired.stdout),
            release_status=released.returncode,
            second_acquisition=second["acquisition"],
            status=result.returncode,
            stdout=result.stdout,
            stderr=result.stderr,
            root_unchanged=state(env) == before,
            slot_after=show_sem(env, "cpu"),
            job=json.loads(show_job(env)[1]),
        )


def probe_path_index_and_repeat():
    with tempfile.TemporaryDirectory(prefix="bs560-") as tmp:
        env = base_env(Path(tmp) / "store.git")
        create(env, "cpu")
        create(env, "cpu-b")
        proc = start_wrapper(env, ["--sem", "cpu*2", "--sem", "cpu-b", "x.md"])
        try:
            acquisition = json.loads(show_job(env)[1])["acquisition"]
            env["GIT_LOCKS_NOW"] = "105"
            first = run(env, "extend", "--job", "j", "--ttl", "30", "--acquisition", acquisition)
            tree_after_first = path_oid(env, "x.md")
            gen1 = {name: generation(env, name) for name in ("cpu", "cpu-b")}
            second = run(env, "extend", "--job", "j", "--ttl", "30", "--acquisition", acquisition)
            gen2 = {name: generation(env, name) for name in ("cpu", "cpu-b")}
            job = json.loads(show_job(env)[1])
            report(
                "path-index-and-repeat",
                first_status=first.returncode,
                first_stdout=first.stdout,
                second_status=second.returncode,
                second_stdout=second.stdout,
                generation_advanced=gen1 != gen2,
                job_expires=job["expires"],
                job_acquisition=job["acquisition"],
                job_record=job.get("record"),
                tree=tree_after_first,
                cpu=show_sem(env, "cpu")["slots"],
                cpu_b=show_sem(env, "cpu-b")["slots"],
                cpu_blob=blob(env, "sem/cpu/slots/j"),
                cpu_b_blob=blob(env, "sem/cpu-b/slots/j"),
            )
        finally:
            stop_wrapper(proc)


def probe_slots_only():
    with tempfile.TemporaryDirectory(prefix="bs560-") as tmp:
        env = base_env(Path(tmp) / "store.git")
        create(env, "cpu")
        # slots-only with may omit a job record; observe claim-less renewal if a job exists.
        proc = None
        try:
            proc = start_wrapper(env, ["--sem", "cpu"])
        except Exception as error:
            report("slots-only-start", error=str(error))
            return
        try:
            shown = show_job(env)
            report("slots-only-show", status=shown[0], stdout=shown[1], stderr=shown[2])
            if shown[0] == 0:
                acquisition = json.loads(shown[1])["acquisition"]
                env["GIT_LOCKS_NOW"] = "105"
                result = run(env, "extend", "--job", "j", "--ttl", "30", "--acquisition", acquisition)
                report(
                    "slots-only-extend",
                    status=result.returncode,
                    stdout=result.stdout,
                    stderr=result.stderr,
                    job=show_job(env)[1],
                    slot=show_sem(env, "cpu"),
                )
        finally:
            stop_wrapper(proc)


def probe_wrong_guard_leaves_slots():
    with tempfile.TemporaryDirectory(prefix="bs560-") as tmp:
        env = base_env(Path(tmp) / "store.git")
        create(env, "cpu")
        proc = start_wrapper(env, ["--sem", "cpu", "x.md"])
        try:
            before = state(env)
            slot_before = show_sem(env, "cpu")["slots"]
            job_before = json.loads(show_job(env)[1])
            result = run(env, "extend", "--job", "j", "--ttl", "30", "--acquisition", "another-acquisition")
            report(
                "wrong-guard",
                status=result.returncode,
                stdout=result.stdout,
                stderr=result.stderr,
                root_unchanged=state(env) == before,
                slot_before=slot_before,
                slot_after=show_sem(env, "cpu")["slots"],
                job_expires_before=job_before["expires"],
                job_expires_after=json.loads(show_job(env)[1])["expires"],
            )
        finally:
            stop_wrapper(proc)


def probe_help():
    with tempfile.TemporaryDirectory(prefix="bs560-") as tmp:
        env = base_env(Path(tmp) / "store.git")
        help_all = run(env, "help")
        help_extend = run(env, "extend", "--help")
        report("help", status=help_all.returncode, stdout=help_all.stdout, stderr=help_all.stderr)
        report("extend-help", status=help_extend.returncode, stdout=help_extend.stdout, stderr=help_extend.stderr)


def main():
    probe_no_slot()
    probe_unguarded_leaves_slots()
    probe_other_job_slot()
    probe_shorten()
    probe_expiry_equality()
    probe_refusal_order("cpu", "cpu-b", "refusal-order-expired-first")
    probe_refusal_order("cpu-b", "cpu", "refusal-order-superseded-first")
    probe_separate_acquire()
    probe_leftover_expired_reuse()
    probe_leftover_live_reuse()
    probe_path_index_and_repeat()
    probe_slots_only()
    probe_wrong_guard_leaves_slots()
    probe_help()
    print(json.dumps({"probe": "done"}))


if __name__ == "__main__":
    main()
