"""Add the macOS signing runner without reformatting a developer's Cargo config."""

import json
import os
from pathlib import Path
import stat
import subprocess
import sys
import tempfile


def check_other_runners(targets, target, config):
    # Cargo rejects multiple matching cfg runners. Ask Cargo to evaluate the
    # actual host predicates, including compound conditions, on an empty crate.
    others = [key for key, value in targets.items() if key != target and
              key.startswith("cfg(") and isinstance(value, dict) and "runner" in value]
    if not others:
        return
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        (root / ".cargo").mkdir()
        (root / ".cargo/config.toml").write_text("".join(
            f"[target.{json.dumps(key, ensure_ascii=False)}]\nrunner = ['unused']\n"
            for key in [target, *others]))
        (root / "Cargo.toml").write_text('[package]\nname="runner-check"\nversion="0.0.0"\n'
                                          '[lib]\npath="lib.rs"\n[workspace]\n')
        (root / "lib.rs").touch()
        result = subprocess.run(["cargo", "check", "--offline", "--quiet"], cwd=root,
                                env={**os.environ, "CARGO_TARGET_DIR": str(root / "target")})
        if result.returncode:
            sys.exit(f"Could not combine the signing runner with the runners in {config}.")


def merged_config(config, original, runner):
    target = 'cfg(target_os = "macos")'
    # Cargo accepts an argv array. A single path can contain spaces.
    entry = "runner = " + json.dumps([str(runner)], ensure_ascii=False) + "\n"
    header = f"[target.'{target}']\n"
    stanza = header + entry
    if original is None:
        return stanza.encode()
    if original == stanza.encode():
        return
    try:
        import tomllib
    except ImportError:
        # Older macOS Python installations ship the TOML parser with pip.
        try:
            import tomli as tomllib
        except ImportError:
            try:
                from pip._vendor import tomli as tomllib
            except ImportError:
                sys.exit(f"Merging {config} needs Python 3.11+ or tomli. You can also add:\n{stanza}")

    source = original.decode()
    try:
        settings = tomllib.loads(source)
    except tomllib.TOMLDecodeError as err:
        sys.exit(f"Could not read {config}: {err}")
    table = settings.setdefault("target", {}).setdefault(target, {})
    if "runner" in table:
        if table["runner"] in ([str(runner)], str(runner)):
            return
        sys.exit(f"{config} already selects a macOS runner. To use Comail signing, set:\n{stanza}")
    check_other_runners(settings["target"], target, config)
    table["runner"] = [str(runner)]

    # Preserve comments, ordering and unrelated keys. For an existing target
    # table, insert the line there. Validate the complete edit with TOML.
    candidates = [source + "\n" + stanza, f"target.'{target}'." + entry + source]
    lines = source.splitlines(keepends=True)
    for i, line in enumerate(lines):
        if not line.lstrip().startswith("["):
            continue
        try:
            is_target = tomllib.loads(line) == {"target": {target: {}}}
        except tomllib.TOMLDecodeError:
            continue
        if is_target:
            candidates.append("".join(lines[:i + 1]) + "\n" + entry + "".join(lines[i + 1:]))
    for candidate in candidates:
        try:
            if tomllib.loads(candidate) == settings:
                return candidate.encode()
        except tomllib.TOMLDecodeError:
            continue
    sys.exit(f"Could not safely add a runner to {config}. Add this setting manually:\n{stanza}")


def configure(directory, runner):
    directory.mkdir(parents=True, exist_ok=True)
    # Cargo prefers the legacy filename if both are present.
    legacy = directory / "config"
    config = (legacy if legacy.exists() else directory / "config.toml").resolve()
    try:
        original = config.read_bytes()
    except FileNotFoundError:
        original = None
    updated = merged_config(config, original, runner)
    if updated is None:
        return
    with tempfile.NamedTemporaryFile(dir=config.parent, delete=False) as f:
        tmp = Path(f.name)
        try:
            f.write(updated)
            f.flush()
            if original is None:
                os.link(tmp, config)  # Never replace a concurrently created config.
                return
            os.chmod(tmp, stat.S_IMODE(config.stat().st_mode))
            if config.read_bytes() != original:
                sys.exit(f"{config} changed during setup. Run setup again.")
            os.replace(tmp, config)
        finally:
            tmp.unlink(missing_ok=True)


if __name__ == "__main__":
    configure(Path(sys.argv[1]), Path(sys.argv[2]))
