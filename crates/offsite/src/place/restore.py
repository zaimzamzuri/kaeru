#!/usr/bin/env python3
"""Brings files back from a backup of Kaeru, without Kaeru. "Read me.txt" says how.

It needs the programs age (1.3 or later) and zstd, and nothing else.
"""
import hashlib, hmac, json, os, pathlib, subprocess, sys, tempfile

HERE = pathlib.Path(__file__).resolve().parent


class Damaged(Exception):
    pass


def run(*command, data=None):
    try:
        done = subprocess.run(command, input=data, stdout=subprocess.PIPE)
    except FileNotFoundError:
        sys.exit(f"The program {command[0]} was not found. Read me.txt says where it comes from.")
    if done.returncode != 0:
        sys.exit(f"{command[0]} did not succeed.")
    return done.stdout


class Backup:
    def __init__(self, key):
        self.key, self.held = key, (None, b"")
        with open(key) as file:
            secret = file.read().strip()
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
            try:
                sealed = (HERE / "packs" / pack[:2] / f"{pack}.age").read_bytes()
            except OSError:
                raise Damaged(f"The pack {pack} is missing.")
            if hashlib.sha256(sealed).hexdigest() != pack:
                raise Damaged(f"The pack {pack} is damaged.")
            self.held = (pack, self.open(sealed))
        data = self.held[1][at:at + size]
        data = data if size == raw else run("zstd", "-d", "-c", "-q", data=data)
        if len(data) != raw:
            raise Damaged(f"A part of the pack {pack} is damaged.")
        return data


def bring_back(backup, date, to, only):
    head, folders, links, lost = backup.date(date), [], [], 0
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
        except Damaged as why:
            path.unlink()
            lost += 1
            print("NOT BACK:", path, "-", why)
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
    if lost:
        sys.exit(f"{lost} files are not back, because something of them is missing or damaged.")


def main():
    # Not every console can show every name.
    sys.stdout.reconfigure(errors="replace")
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
    text = pathlib.Path(key).read_bytes() if key else run("age", "-d", str(HERE / "key.age"))
    # There can be other lines around it, as in the file with the recovery key.
    secret = next((line.strip() for line in text.splitlines() if line.startswith(b"AGE-SECRET-KEY-")), None)
    if secret is None:
        sys.exit("There is no key in this file.")
    with tempfile.TemporaryDirectory() as folder:
        key = os.path.join(folder, "key.txt")
        with open(os.open(key, os.O_CREAT | os.O_WRONLY, 0o600), "wb") as file:
            file.write(secret + b"\n")
        try:
            bring_back(Backup(key), words[0], pathlib.Path(words[1]), only)
        except Damaged as why:
            sys.exit(f"The list of this date cannot be read. {why}")


main()
