#!/usr/bin/env python3
"""Exercise installer transactions without root or changing any OS service.

The helper is copied into a private temporary sandbox. Its systemd and lock
paths are rewritten and asserted before execution. systemctl and every file
mutation command are replaced by mocks that reject paths outside that sandbox.
Run directly with Python's standard library; never use sudo.
"""
from __future__ import annotations

import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import textwrap

REPOSITORY = Path(__file__).resolve().parents[2]
HELPER = REPOSITORY / "src-tauri/scripts/install-system-service.sh"
MARKER = "# Llama Deck managed service; UID=501\n"
PREVIOUS_UNIT = (
    MARKER
    + "[Unit]\nDescription=Existing configured service\n"
    + "[Service]\nUser=501\nExecStart=/old/binary\n"
    + "[Install]\nWantedBy=multi-user.target\n"
)

# A single sandbox-checking executable implements all mocked commands. No mock
# shells out to a real systemctl, installer, file-copy tool or privilege helper.
MOCK = r'''
import json, os, pathlib, shutil, sys, tempfile
sandbox = pathlib.Path(os.environ["QA_SANDBOX"]).resolve()
state_path = pathlib.Path(os.environ["QA_STATE"])
name = pathlib.Path(sys.argv[0]).name
args = sys.argv[1:]

def inside(value):
    path = pathlib.Path(value)
    assert path.is_absolute(), (name, "relative path rejected", value)
    assert path.resolve().is_relative_to(sandbox), (name, "path escaped sandbox", value)
    return path

def operands(values):
    return [inside(value) for value in values if value != "--" and not value.startswith("-")]

if name == "id":
    assert args == ["-u"]
    print(0)  # Simulate pkexec's UID; the test itself refuses to run as root.
elif name == "getent":
    assert args == ["passwd", "501"]
    print("qa:x:501:20:qa:/fake/home:/bin/bash")
elif name == "stat":
    assert args[:2] == ["-c", "%u"]
    path = inside(args[-1])
    print(501 if path.name == "data" else 0)
elif name == "flock":
    assert args == ["-n", "9"]
elif name == "realpath":
    assert args[:2] == ["-e", "--"]
    path = inside(args[-1])
    assert path.exists()
    print(path.resolve())
elif name == "install":
    paths = []; directory = False; mode = None; index = 0
    while index < len(args):
        value = args[index]
        if value == "-d":
            directory = True; index += 1
        elif value in ("-o", "-g", "-m"):
            if value == "-m": mode = int(args[index + 1], 8)
            else: assert args[index + 1] == "root"
            index += 2
        elif value == "--": index += 1
        else: paths.append(inside(value)); index += 1
    if directory:
        for path in paths:
            path.mkdir(parents=True, exist_ok=True)
            path.chmod(mode or 0o755)
    else:
        assert len(paths) == 2
        shutil.copyfile(paths[0], paths[1])
        paths[1].chmod(mode or 0o644)
elif name == "cp":
    assert args[:2] == ["-p", "--"]
    source, destination = operands(args[2:])
    shutil.copy2(source, destination)
elif name == "mv":
    assert args[:2] == ["-f", "--"]
    source, destination = operands(args[2:])
    source.replace(destination)
elif name == "rm":
    assert args[0] in ("-f", "-rf") and args[1] == "--"
    for path in operands(args[2:]):
        if path.is_dir():
            assert args[0] == "-rf"
            shutil.rmtree(path)
        else: path.unlink(missing_ok=True)
elif name == "mktemp":
    assert args[0] == "-d" and len(args) == 2
    template = inside(args[1]); assert template.name.endswith("XXXXXX")
    print(tempfile.mkdtemp(prefix=template.name[:-6], dir=template.parent))
elif name == "cmp":
    assert args[:2] == ["-s", "--"]
    first, second = operands(args[2:])
    sys.exit(0 if first.read_bytes() == second.read_bytes() else 1)
elif name == "systemctl":
    state = json.loads(state_path.read_text()); operation = args[0]
    unit = state_path.parent / "units/llama-deck-501.service"
    exists = unit.exists()
    state.setdefault("calls", []).append(args)
    def save(): state_path.write_text(json.dumps(state))
    if operation == "show":
        prop = next((value.split("=", 1)[1] for value in args if value.startswith("--property=")), "")
        print({"Version": "259", "FragmentPath": str(unit) if exists else "", "LoadState": "loaded" if exists or state.get("active") else "not-found"}.get(prop, ""))
        save(); sys.exit(0)
    if operation == "is-enabled":
        enabled = state.get("enabled", "disabled") if exists else "not-found"
        if "--quiet" not in args: print(enabled)
        save(); sys.exit(0 if enabled.startswith("enabled") else 1)
    if operation == "is-active":
        save(); sys.exit(0 if state.get("active", False) else 3)
    if operation == "daemon-reload": pass
    elif operation == "enable":
        state["enabled"] = "enabled-runtime" if "--runtime" in args else "enabled"
        if "--now" in args: state["active"] = not state.get("exits_immediately", False)
    elif operation == "disable":
        state["enabled"] = "disabled"
        if "--now" in args: state["active"] = False
    elif operation == "start": state["active"] = True
    elif operation == "stop": state["active"] = False
    else: raise AssertionError(args)
    failure = state.get("fail")
    matches = failure == operation or failure == "enable-now" and operation == "enable" and "--now" in args or failure == "disable-now" and operation == "disable" and "--now" in args
    if matches and not state.get("failed_once"):
        state["failed_once"] = True; save(); sys.exit(1)
    if state.get("rollback_fail") and state.get("failed_once") and operation == "stop":
        save(); sys.exit(1)
    save()
else:
    raise AssertionError(("Unexpected mock command", name, args))
'''


def exercise(sandbox: Path) -> list[dict]:
    commands = sandbox / "commands"
    commands.mkdir()
    for name in (
        "id", "getent", "stat", "flock", "realpath", "install", "cp", "mv",
        "rm", "mktemp", "cmp", "systemctl",
    ):
        executable = commands / name
        executable.write_text(f"#!{sys.executable}\n" + textwrap.dedent(MOCK))
        executable.chmod(0o755)
    source = HELPER.read_text()
    results: list[dict] = []

    def run(
        name: str, *, mode="enable", previous=False, enabled="disabled",
        active=False, fail=None, rollback_fail=False, unrecognized=False,
        symlink=False, exits_immediately=False,
    ):
        directory = sandbox / name
        directory.mkdir()
        units = directory / "units"
        units.mkdir()
        lock = directory / "locks"
        data = directory / "data"
        data.mkdir()
        resources = directory / "resources"
        resources.mkdir()
        executable = directory / "app"
        executable.write_text("#!/bin/sh\nexit 0\n")
        executable.chmod(0o755)
        unit = units / "llama-deck-501.service"
        if previous:
            unit.write_text("unrelated\n" if unrecognized else PREVIOUS_UNIT)
        if symlink:
            target = directory / "unrelated.service"
            target.write_text("keep this\n")
            unit.symlink_to(target)
        state_path = directory / "state.json"
        state_path.write_text(json.dumps({
            "enabled": enabled, "active": active, "fail": fail,
            "rollback_fail": rollback_fail, "exits_immediately": exits_immediately,
        }))
        copied_helper = source.replace("/etc/systemd/system", str(units)).replace(
            "/run/llama-deck", str(lock),
        )
        assert "/etc/systemd" not in copied_helper and "/run/llama-deck" not in copied_helper
        assert not re.search(r"/[\w/.-]+/(?:systemctl|install|cp|mv|rm|mktemp)\b", copied_helper)
        helper = directory / "helper.sh"
        helper.write_text(copied_helper)
        environment = {
            **os.environ, "PATH": str(commands) + ":" + os.environ["PATH"],
            "HOME": str(directory), "PKEXEC_UID": "501",
            "QA_STATE": str(state_path), "QA_SANDBOX": str(sandbox),
        }
        outcome = subprocess.run(
            ["bash", str(helper), mode, "501", str(executable), str(resources), str(data)],
            env=environment, text=True, capture_output=True, timeout=30,
        )
        final = json.loads(state_path.read_text())
        failure = (name, outcome.returncode, outcome.stderr, final)
        if unrecognized or symlink:
            assert outcome.returncode == 2, failure
            assert not final.get("calls"), failure
        elif rollback_fail:
            assert outcome.returncode == 75, failure
        elif fail or exits_immediately:
            assert outcome.returncode == 1, failure
            assert unit.exists() == previous, failure
            if previous:
                assert unit.read_text() == PREVIOUS_UNIT, failure
            assert final["enabled"] == enabled and final["active"] == active, failure
        else:
            assert outcome.returncode == 0, failure
            if mode == "enable":
                assert unit.read_text().startswith(MARKER), failure
                assert final["enabled"] == "enabled" and final["active"], failure
            else:
                assert final["enabled"] == "disabled" and not final["active"], failure
        assert not list(units.glob(".llama-deck-change.*")), (name, "transaction leaked")
        results.append({"scenario": name, "exit": outcome.returncode, "passed": True})

    run("enable-success")
    run("enable-new-partial-start-failure", fail="enable-now")
    run("enable-new-daemon-reload-failure", fail="daemon-reload")
    run("replace-active-service-failure", previous=True, enabled="enabled", active=True, fail="enable-now")
    run("replace-runtime-enabled-service-failure", previous=True, enabled="enabled-runtime", active=True, fail="enable-now")
    run("disable-success", mode="disable", previous=True, enabled="enabled", active=True)
    run("disable-partial-failure", mode="disable", previous=True, enabled="enabled", active=True, fail="disable-now")
    run("rollback-incomplete", fail="enable-now", rollback_fail=True)
    run("reject-unrelated-unit", previous=True, unrecognized=True)
    run("reject-symlink-unit", symlink=True)
    run("reject-immediately-exited-service", exits_immediately=True)
    return results


def main():
    if os.geteuid() == 0:
        raise SystemExit("Run this mock test without sudo/root; no administrator access is needed.")
    # Keep the sandbox outside /tmp, which the real helper correctly rejects as
    # a boot-time executable/resource location. TemporaryDirectory removes it.
    with tempfile.TemporaryDirectory(prefix=".llama-deck-service-tests-", dir=Path.home()) as temporary:
        sandbox = Path(temporary).resolve()
        assert sandbox.parent == Path.home().resolve()
        assert sandbox.stat().st_mode & 0o777 == 0o700
        results = exercise(sandbox)
    print(json.dumps(results, indent=2))


if __name__ == "__main__":
    main()
