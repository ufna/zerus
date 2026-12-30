"""Install a local Windows Dev pair with a reviewed portable runtime."""
import hashlib
import json
import os
from pathlib import Path
import re
import stat
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
PAIR = {"hgs.exe", "hgs-tray.exe"}
CONNECTOR = "zerus-mobile-connector.exe"
CRT = {"msvcp140.dll", "vcruntime140.dll", "vcruntime140_1.dll"}
OPTIONAL = {"concrt140.dll", "msvcp140_1.dll", "msvcp140_2.dll", "msvcp140_atomic_wait.dll",
            "msvcp140_codecvt_ids.dll", "vccorlib140.dll", "vcruntime140_threads.dll"}
RUNTIME = PAIR | CRT | {CONNECTOR}
SHA = re.compile(r"[0-9a-f]{64}")
LIMIT = 256 * 1024 * 1024


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def folder(path):
    require(path.is_absolute() and ".." not in path.parts and not path.drive.startswith("\\"),
            "Expected an absolute local path")
    for parent in (*reversed(path.parents), path):
        info = parent.lstat()
        require(stat.S_ISDIR(info.st_mode) and not reparse(info), "Unexpected folder or link")


def reparse(info):
    return getattr(info, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT


def regular(path, cap):
    info = path.lstat()
    require(stat.S_ISREG(info.st_mode) and not reparse(info) and info.st_nlink == 1
            and 0 < info.st_size <= cap, f"Unexpected file or size for {path.name}")
    return info


def unique(pairs):
    result = dict(pairs)
    require(len(pairs) == len(result), "Duplicate JSON key")
    return result


def document(path, digest, cap):
    folder(path.parent)
    regular(path, cap)
    with path.open("rb") as stream:
        raw = stream.read(cap + 1)
    require(len(raw) <= cap and hashlib.sha256(raw).hexdigest() == digest, "Review SHA256 mismatch")
    return json.loads(raw.decode("utf-8"), object_pairs_hook=unique)


def reviewed(path, digest):
    review = document(path, digest, 16384)
    require(isinstance(review, dict) and set(review) == {"source_commit", "dev_build_number", "cli_version", "old", "new"}
            and re.fullmatch("[0-9a-f]{40}", review["source_commit"])
            and re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", review["cli_version"])
            and type(review["dev_build_number"]) is int and 0 < review["dev_build_number"] < 2**63,
            "Invalid source identity")
    old, new = review["old"], review["new"]
    require(isinstance(old, dict) and isinstance(new, dict) and set(new) == PAIR
            and RUNTIME <= old.keys() <= RUNTIME | OPTIONAL
            and all(isinstance(value, str) and SHA.fullmatch(value) for value in [*old.values(), *new.values()]),
            "Expected both executable pairs and the reviewed Microsoft runtime")
    return review


def portable_identity(root):
    path = root / "build-info.json"
    regular(path, 65536)
    with path.open("rb") as stream:
        info = json.loads(stream.read(65537), object_pairs_hook=unique)
    require(isinstance(info, dict) and info.get("product") == "Zerus" and info.get("desktop") == "tauri"
            and info.get("platform") == "Windows" and info.get("architecture") == "x86_64",
            "Expected an extracted Windows portable Tauri build")
    return info


def transfer(path, expected, target=None):
    before = regular(path, LIMIT)
    digest = hashlib.sha256()
    with path.open("rb") as source:
        size = 0
        while chunk := source.read(1024 * 1024):
            size += len(chunk)
            require(size <= before.st_size, f"Unexpected growth of {path.name}")
            digest.update(chunk)
            if target:
                target.write(chunk)
    after = regular(path, LIMIT)
    require(os.path.samestat(before, after) and size == before.st_size == after.st_size
            and digest.hexdigest() == expected, f"Unexpected bytes in {path.name}")


def check_stage(stage, expected):
    folder(stage)
    require({file.name for file in stage.iterdir()} == expected.keys(), "Unexpected staged files")
    for name, sha in expected.items():
        transfer(stage / name, sha)


def verify_build(stage, scratch, review):
    # No live home, custom CLI, diagnostic switches or inherited PATH.
    environment = {key: os.environ[key] for key in ("SYSTEMROOT", "WINDIR", "SYSTEMDRIVE") if key in os.environ}
    system = Path(environment.get("SYSTEMROOT", r"C:\Windows"))
    environment["PATH"] = os.pathsep.join(map(str, (system / "System32", system)))
    for key in ("HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "TEMP", "HGS_CONFIG_DIR", "HGS_STATE_DIR"):
        (scratch / key).mkdir()
        environment[key] = str(scratch / key)

    def report(program, flag):
        return subprocess.check_output([stage / program, flag], stdin=subprocess.DEVNULL, env=environment,
                                       cwd=scratch, timeout=30, text=True, encoding="utf-8").strip()

    require(report("hgs.exe", "--version") == "hgs " + review["cli_version"], "Unexpected CLI version")
    info = json.loads(report("hgs-tray.exe", "--build-info"), object_pairs_hook=unique)
    number = review["dev_build_number"]
    require(isinstance(info, dict) and info.get("sourceCommit") == review["source_commit"]
            and info.get("sourceDirty") is False and type(info.get("devBuildNumber")) is int
            and info["devBuildNumber"] == number
            and re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", info.get("version", ""))
            and re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+-dev\." + str(number), info.get("versionName", "")),
            "Unexpected Dev build identity")
    return {"product": "Zerus", "platform": "Windows", "architecture": "x86_64", "desktop": "tauri",
            "version": info["version"], "version_name": info["versionName"], "cli_version": review["cli_version"],
            "source_commit": review["source_commit"], "dev_build_number": number, "local_build": True}


def programs():
    # Keep promotion separate from Inno Setup's own per-user upgrades.
    import ctypes
    import winreg
    uninstall = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{6F1B0C52-7E3A-4D8B-9C41-2A5E8F0D3B17}_is1"
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, uninstall):
            raise ValueError("Use the registered Windows installer for upgrades")
    except FileNotFoundError:
        pass
    local = ctypes.create_unicode_buffer(260)
    require(ctypes.windll.shell32.SHGetFolderPathW(None, 0x001C, None, 0, local) == 0,
            "Cannot locate the current Windows profile")
    return Path(local.value) / "Programs"


def idle(path):
    # An executable mapped into a running process cannot be opened for
    # exclusive write. OPEN_EXISTING never changes the file or stops a process.
    import ctypes
    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel.CreateFileW.argtypes = [ctypes.c_wchar_p, ctypes.c_ulong, ctypes.c_ulong, ctypes.c_void_p,
                                   ctypes.c_ulong, ctypes.c_ulong, ctypes.c_void_p]
    kernel.CreateFileW.restype = ctypes.c_void_p
    handle = kernel.CreateFileW(str(path), 0x40000000, 0, None, 3, 0, None)
    if handle == ctypes.c_void_p(-1).value:
        raise ctypes.WinError(ctypes.get_last_error())
    kernel.CloseHandle(ctypes.c_void_p(handle))


def confirm_portable(root, inventory):
    folder(root)
    portable_identity(root)
    permitted = RUNTIME | OPTIONAL | {"build-info.json", "conpty.dll", "OpenConsole.exe", "LICENSE",
                                      "THIRD_PARTY_NOTICES.md", "README.txt"}
    require(isinstance(inventory, dict) and len(inventory) <= 10000
            and RUNTIME | {"build-info.json", "conpty.dll", "OpenConsole.exe"} <= inventory.keys(),
            "Incomplete portable inventory")
    todo = [root]
    seen = set()
    size = 0
    entries = 0
    while todo:
        directory = todo.pop()
        folder(directory)
        count = 0
        for path in directory.iterdir():
            count += 1
            entries += 1
            require(entries <= 20000, "Too many portable entries")
            relative = path.relative_to(root)
            name = relative.as_posix()
            info = path.lstat()
            require(not reparse(info) and (name in permitted or name == "licenses" or name.startswith("licenses/")),
                    "Unrecognized entry or link in the portable folder")
            if stat.S_ISDIR(info.st_mode):
                require(relative.parts[0] == "licenses" and len(relative.parts) <= 12,
                        "Unexpected portable directory")
                todo.append(path)
            else:
                size += info.st_size
                require(name in inventory and size <= 500_000_000, "Unreviewed or oversized portable file")
                transfer(path, inventory[name])
                seen.add(name)
        require(count, "Unexpected empty directory")
    require(seen == inventory.keys(), "Portable inventory changed")
    for name in (*PAIR, CONNECTOR, "OpenConsole.exe"):
        idle(root / name)


def promote(stage, expected, old, number, inventory):
    current = programs() / "Zerus"
    backup = current.with_name(f"Zerus-Before-{number}")
    require(current.parent == old.parent and current != old, "Expected a different sibling of Programs/Zerus")
    require(not os.path.lexists(backup), "Rollback folder already exists")
    identity = current.lstat()
    confirm_portable(current, inventory)
    require(os.path.samestat(identity, current.lstat()), "Original folder changed")
    current.rename(backup)
    try:
        # Re-read after the name change to catch a changed tree or a
        # racing launch. Never overwrite another program's new folder.
        require(os.path.samestat(identity, backup.lstat()), "Unexpected rollback folder")
        confirm_portable(backup, inventory)
        check_stage(stage, expected)
        require(not os.path.lexists(current), "Another installation appeared")
        stage.rename(current)
    except BaseException:
        try:
            if os.path.lexists(current) or not os.path.samestat(identity, backup.lstat()):
                raise OSError("Original folder changed")
            backup.rename(current)
        except OSError as error:
            raise ValueError(f"Original retained in {backup}. Inspect both paths before restoring.") from error
        raise
    return current


def install(old, candidate, manifest, digest, promotion=None):
    review = reviewed(manifest, digest)
    folder(old)
    folder(candidate)
    require(portable_identity(old).get("cli_version") == review["cli_version"], "Expected the same CLI version")
    destination = old.with_name(f"Zerus-Dev-{review['dev_build_number']}")
    if not promotion:
        require(not os.path.lexists(destination), "Dev destination already exists")
    pins = json.loads((ROOT / "packaging/windows/conpty.json").read_bytes())["files"]
    require(set(pins) == {"conpty.dll", "OpenConsole.exe"}, "Unexpected ConPTY pin")
    require({file.name for file in candidate.iterdir()} == PAIR, "Expected only two candidate executables")
    allowed = {*review["old"], "conpty.dll", "openconsole.exe"}
    require(all(file.name.lower() in allowed for file in old.iterdir() if file.suffix.lower() in {".exe", ".dll"}),
            "Unexpected portable executable or runtime")
    for name in PAIR:
        transfer(old / name, review["old"][name])
    # Never update a running installation in place. Prepare a complete
    # directory before any rename, including a promotion of an idle copy.
    expected = {name: sha for name, sha in review["old"].items() if name not in PAIR}
    expected.update({name: pin["sha256"] for name, pin in pins.items()})
    expected.update(review["new"])
    with tempfile.TemporaryDirectory(dir=old.parent, prefix=".zerus-pair-") as work:
        scratch = Path(work)
        stage = scratch / "payload"
        stage.mkdir()
        for name, sha in expected.items():
            source = candidate if name in PAIR else old
            with (stage / name).open("xb") as target:
                transfer(source / name, sha, target)
                target.flush()
                os.fsync(target.fileno())
        check_stage(stage, expected)
        metadata = verify_build(stage, scratch, review)
        raw = json.dumps(metadata, indent=2).encode("utf-8")
        with (stage / "build-info.json").open("xb") as target:
            target.write(raw)
            target.flush()
            os.fsync(target.fileno())
        expected["build-info.json"] = hashlib.sha256(raw).hexdigest()
        check_stage(stage, expected)
        if promotion:
            return promote(stage, expected, old, review["dev_build_number"], document(*promotion, 2 * 1024 * 1024))
        # On Windows rename refuses any existing destination, including an
        # empty directory created after the preflight. There is no copy fallback.
        stage.rename(destination)
    return destination


if __name__ == "__main__":
    try:
        require(os.name == "nt" and (len(sys.argv) == 5 or len(sys.argv) == 8 and sys.argv[5] == "--promote"),
                "Use install.sh --windows-portable-pair on Windows")
        import ctypes
        ctypes.windll.kernel32.SetErrorMode(0x0001 | 0x0002)
        promote_args = (Path(sys.argv[6]), sys.argv[7]) if len(sys.argv) == 8 else None
        print(install(*map(Path, sys.argv[1:4]), sys.argv[4], promote_args))
    except (OSError, ValueError, TypeError, subprocess.SubprocessError) as error:
        raise SystemExit(f"Windows portable installation refused: {error}") from None
