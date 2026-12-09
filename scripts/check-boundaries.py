#!/usr/bin/env python3
"""Check crate dependency direction and a few source-level boundaries."""

import json
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
ALLOWED = {
    "antheia-text": set(),
    "antheia-md": set(),
    "antheia-theme": set(),
    "antheia-io": set(),
    "antheia-media": set(),
    "antheia-typeset": {"antheia-md"},
    "antheia-engine": {"antheia-text", "antheia-md", "antheia-typeset"},
    "antheia-export": {"antheia-md", "antheia-engine", "antheia-media"},
    "antheia-view": {"antheia-engine", "antheia-md", "antheia-media", "antheia-theme"},
    "antheia-app": {
        "antheia-engine",
        "antheia-export",
        "antheia-io",
        "antheia-md",
        "antheia-media",
        "antheia-theme",
        "antheia-view",
    },
}
CPUI_ALLOWED = {"antheia-view", "antheia-app"}
MEMORY_ONLY = {"antheia-text", "antheia-md", "antheia-typeset", "antheia-theme", "antheia-engine"}
IO_PATTERN = re.compile(
    r"\bstd::fs\b|\b(?:fs|File|OpenOptions)::(?:open|create|new|write|read|read_to_string|read_dir|rename|copy|remove_file|remove_dir|create_dir_all)\b"
)
CPUI_PATH_PATTERN = re.compile(r"\bcpui(?:_[a-z]+)?\b")


def workspace_crates(metadata):
    members = set(metadata["workspace_members"])
    crates = {}
    for package in metadata["packages"]:
        manifest = Path(package["manifest_path"]).resolve()
        try:
            relative = manifest.relative_to(ROOT / "crates")
        except ValueError:
            continue
        if package["id"] in members and package["name"].startswith("antheia-"):
            if relative.parts and relative.parts[0].startswith("antheia-"):
                crates[package["name"]] = package
    return crates


def dependency_target(dependency):
    return dependency["name"]


def metadata_errors(metadata):
    crates = workspace_crates(metadata)
    errors = []
    for missing in sorted(ALLOWED.keys() - crates.keys()):
        errors.append(f"预期的 workspace crate 不存在：{missing}")
    for name, package in sorted(crates.items()):
        if name not in ALLOWED:
            errors.append(f"新 crate 尚未纳入依赖边界表：{name}")
            continue
        for dependency in package["dependencies"]:
            target = dependency_target(dependency)
            if target.startswith("antheia-") and target not in crates:
                errors.append(f"{name} 依赖了不在根 crates 工作区内的 {target}")
            if target in crates and target not in ALLOWED[name]:
                alias = dependency.get("rename")
                suffix = f"（别名 {alias}）" if alias != target else ""
                errors.append(f"{name} 不该依赖 {target}{suffix}")
            if target == "cpui" and name not in CPUI_ALLOWED:
                errors.append(f"{name} 不该依赖 cpui")
    return errors


def run_boundary_probes():
    def package(name, dependencies=()):
        return {
            "id": name,
            "name": name,
            "manifest_path": str(ROOT / "crates" / name / "Cargo.toml"),
            "dependencies": list(dependencies),
        }

    packages = {name: package(name) for name in ALLOWED}
    packages["antheia-typeset"]["dependencies"] = [{"name": "antheia-md"}]
    metadata = {"workspace_members": [item["id"] for item in packages.values()], "packages": list(packages.values())}
    if metadata_errors(metadata):
        raise AssertionError("允许依赖 antheia-typeset → antheia-md 未通过")

    packages["antheia-typeset"]["dependencies"] = [{"name": "antheia-engine"}]
    metadata["packages"] = list(packages.values())
    errors = metadata_errors(metadata)
    if not any("antheia-typeset 不该依赖 antheia-engine" in error for error in errors):
        raise AssertionError("禁止依赖 probe 未被拒绝")

    packages["antheia-typeset"]["dependencies"] = [
        {"name": "antheia-engine", "rename": "foundation"}
    ]
    errors = metadata_errors(metadata)
    if not any("别名 foundation" in error for error in errors):
        raise AssertionError("依赖别名 probe 未被拒绝")

    new_crate = package("antheia-new")
    metadata["workspace_members"] = [*metadata["workspace_members"], new_crate["id"]]
    metadata["packages"] = [*packages.values(), new_crate]
    if not any("新 crate 尚未纳入依赖边界表：antheia-new" in error for error in metadata_errors(metadata)):
        raise AssertionError("新增 workspace crate probe 未被枚举并拒绝")

    probe_path = ROOT / "boundary-probe.rs"
    if not source_file_errors("antheia-text", probe_path, ["use cpui::Ui;"]):
        raise AssertionError("cpui 源码 probe 未被拒绝")
    if source_file_errors("antheia-text", probe_path, ["// cpui::Ui"]):
        raise AssertionError("注释中的 cpui 被错误拒绝")
    if not source_file_errors("antheia-text", probe_path, ["use std::fs::OpenOptions;"]):
        raise AssertionError("文件 IO 源码 probe 未被拒绝")
    if source_file_errors("antheia-text", probe_path, ["//! 超过 500 行：拆分会破坏一个概念"] + ["fn line() {}"] * 501):
        raise AssertionError("带豁免说明的长文件 probe 被错误拒绝")
    if not source_file_errors("antheia-text", probe_path, ["fn line() {}"] * 501):
        raise AssertionError("无豁免说明的长文件 probe 未被拒绝")


def source_file_errors(name, path, lines):
    errors = []
    if name not in CPUI_ALLOWED:
        for number, line in enumerate(lines, 1):
            stripped = line.lstrip()
            if stripped.startswith(("//", "/*", "*")):
                continue
            if CPUI_PATH_PATTERN.search(line):
                errors.append(f"下层 crate 出现 cpui 路径：{path}:{number}")

    if name in MEMORY_ONLY and "tests" not in path.parts:
        for number, line in enumerate(lines, 1):
            stripped = line.lstrip()
            if stripped.startswith(("//", "/*", "*")):
                continue
            if IO_PATTERN.search(line):
                errors.append(f"纯内存 crate 出现文件 IO：{path}:{number}")

    if len(lines) > 500 and not re.match(r"^//! 超过 500 行：\S", lines[0] if lines else ""):
        errors.append(f"源文件超过 500 行且未说明原因：{path} ({len(lines)} 行)")
    return errors


def source_boundary_errors(crates):
    errors = []
    for name, package in sorted(crates.items()):
        source = Path(package["manifest_path"]).resolve().parent / "src"
        if not source.exists():
            continue
        for path in source.rglob("*.rs"):
            errors.extend(source_file_errors(name, path, path.read_text(encoding="utf-8").splitlines()))
    return errors


def main():
    run_boundary_probes()
    cargo = os.environ.get("CARGO") or shutil.which("cargo") or shutil.which("cargo.exe")
    if cargo is None and os.name == "nt":
        windows_path = os.environ.get("Path", "")
        cargo = next(
            (
                str(candidate)
                for directory in windows_path.split(os.pathsep)
                if (candidate := Path(directory) / "cargo.exe").is_file()
            ),
            None,
        )
    if cargo is None:
        raise FileNotFoundError("找不到 cargo，请设置 CARGO 环境变量")
    result = subprocess.run(
        [cargo, "metadata", "--format-version", "1", "--no-deps", "--manifest-path", str(ROOT / "Cargo.toml")],
        cwd=ROOT,
        check=True,
        capture_output=True,
        text=True,
    )
    metadata = json.loads(result.stdout)
    crates = workspace_crates(metadata)
    errors = metadata_errors(metadata) + source_boundary_errors(crates)
    if errors:
        for error in errors:
            print(f"✗ {error}")
        print("\n边界检查未通过。")
        return 1
    print("✓ Cargo metadata 枚举的 crate 依赖符合边界表")
    print("✓ cpui、纯内存 IO 与 500 行约束通过")
    print("✓ 允许/禁止依赖和新增 crate 正反 probes 通过")
    print("\n边界检查通过。")
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except (OSError, subprocess.CalledProcessError, json.JSONDecodeError, AssertionError) as error:
        print(f"✗ 边界检查无法完成：{error}", file=sys.stderr)
        raise SystemExit(1)
