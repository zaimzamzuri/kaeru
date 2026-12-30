#!/usr/bin/env python3
"""Brings files back from a backup of Kaeru, without Kaeru. "Read me.txt" says how.

It needs the programs age (1.3 or later) and zstd, and nothing else.
"""
import hashlib, hmac, json, os, pathlib, subprocess, sys, tempfile

HERE = pathlib.Path(__file__).resolve().parent


def run(*command, data=None):
    done = subprocess.run(command, input=data, stdout=subprocess.PIPE)
    if done.returncode != 0:
        sys.exit(f"{command[0]} did not succeed.")
    return done.stdout


class Backup:
    def __init__(self, key):
        self.key, self.held = key, (None, b"")
        secret = next(l.strip() for l in open(key) if l.startswith("AGE-SECRET-KEY-"))
        self.marker = hmac.digest(secret.encode(), b"Kaeru dates", "sha256")

    def open(self, sealed):
        return run("age", "-d", "-i", self.key, data=sealed)

    def date(self, name):
        text, mark = self.open((HERE / "dates" / f"{name}.age").read_bytes()).rstrip(b"\n").rsplit(b"\n", 1)
        if not hmac.compare_digest(hmac.digest(self.marker, text, "sha256").hex().encode(), mark):
            sys.exit("This date was not written by this backup. Somebody else has changed it.")
        return json.loads(text)

    def part(self, pack, at, size, raw, _):
        if self.held[0] != pack:
            sealed = (HERE / "packs" / pack[:2] / f"{pack}.age").read_bytes()
            if hashlib.sha256(sealed).hexdigest() != pack:
                sys.exit(f"The pack {pack} is damaged.")
            self.held = (pack, self.open(sealed))
        data = self.held[1][at:at + size]
        data = data if size == raw else run("zstd", "-d", "-c", "-q", data=data)
        if len(data) != raw:
            sys.exit(f"A part of the pack {pack} is damaged.")
        return data


def bring_back(backup, date, to, only):
    head, folders, links = backup.date(date), [], []
    lines = b"".join(backup.part(*part) for part in head["parts"]).splitlines()
    for item in map(json.loads, lines):
        names = item["path"].split("\\")
        if only and names[:len(only)] != only:
            continue
        if any(name in ("", ".", "..") or "/" in name or (os.name == "nt" and ":" in name) for name in names):
            sys.exit("The list names something that cannot be.")
        path, time = to.joinpath(*names), max(0, item["modified"] // 10_000_000 - 11_644_473_600)
        if item.get("folder"):
            path.mkdir(parents=True, exist_ok=True)
            folders.append((path, time, item.get("mode")))
            continue
        path.parent.mkdir(parents=True, exist_ok=True)
        if "link" in item:
            links.append((path, item["link"]))
            continue
        try:
            with open(path, "xb") as file:
                for part in item.get("parts", []):
                    file.write(backup.part(*part))
        except FileExistsError:
            print("is there already:", path)
            continue
        os.utime(path, (time, time))
        if "mode" in item:
            os.chmod(path, item["mode"])
        print(path)
    for path, leads in links:
        if os.name == "nt" or os.path.lexists(path):
            print("a link to", leads, "was not made:", path)
        else:
            os.symlink(leads, path)
    for path, time, mode in reversed(folders):
        os.utime(path, (time, time))
        if mode:
            os.chmod(path, mode)


def main():
    words = sys.argv[1:]
    key = None
    if "--key" in words:
        at = words.index("--key")
        key = words[at + 1]
        del words[at:at + 2]
    dates = sorted(file.stem for file in (HERE / "dates").glob("*.age"))
    if not words:
        return print("\n".join(dates) or "There are no dates here.")
    if len(words) < 2 or words[0] not in dates:
        sys.exit("python3 restore.py DATE FOLDER [PATH]\nWithout anything it shows the dates.")
    only = [name for name in words[2].replace("/", "\\").split("\\") if name] if len(words) > 2 else []
    with tempfile.TemporaryDirectory() as folder:
        if key is None:
            key = os.path.join(folder, "key.txt")
            with open(os.open(key, os.O_CREAT | os.O_WRONLY, 0o600), "wb") as file:
                file.write(run("age", "-d", str(HERE / "key.age")))
        bring_back(Backup(key), words[0], pathlib.Path(words[1]), only)


main()
