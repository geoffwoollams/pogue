#!/usr/bin/env python3
"""Write the signed list (src/net/signed.rs): what Pogue and all that games run on should be, for computers without internet.

  sign-list.py --public KEY.pem
      only prints the key's public half, as PUBLIC_KEYS in src/net/signed.rs has it

  sign-list.py KEY.pem OUT --before OLD --file NAME VERSION ARCH FILE ... --list FILE ... --known knownapps.json
      KEY.pem    an Ed25519 key (openssl genpkey -algorithm ed25519 -out KEY.pem); --key2 KEY2.pem signs with a second one too
      OUT        the list to write
      --before   the list before this one: its files are kept beside the new ones, and the number goes on from its number.
                 It has to be signed with KEY.pem or KEY2.pem
      --file     a released file, as "pogue 1.0.0 x86_64 dist/pogue-x86_64", "wine-pogue TAG x86_64 FILE" or
                 "pogue-manager 1.0.0 x86_64 FILE" (ARCH: x86_64, aarch64 or any); again for each file. Of an .xz it also
                 says what is in it, which is what a delta makes
      --list     a list of downloads, by its own file name; again for each
      --keep     how many versions of each file stay in the list (3)

openssl does the signing; the key is read by nothing else."""
import argparse
import hashlib
import json
import lzma
import os
import re
import subprocess
import sys
import tempfile
import time

HEAD = "pogue-signed-list 1"
CONTEXT = b"pogue signed list 1\n"
ARCHS = ("x86_64", "aarch64", "any")
NAMES = ("pogue", "wine-pogue", "pogue-manager")
MOST = 16 << 20


def openssl(*args, data=None):
    r = subprocess.run(["openssl", *args], input=data, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    if r.returncode:
        sys.exit("openssl %s: %s" % (args[0], r.stderr.decode(errors="replace").strip()))
    return r.stdout


def public(key):
    der = openssl("pkey", "-in", key, "-pubout", "-outform", "DER")
    # (Ed25519's: twelve bytes that say so, and the key)
    if len(der) != 44 or der[:12].hex() != "302a300506032b6570032100":
        sys.exit("%s: not an Ed25519 key" % key)
    return der[12:].hex()


def sign(key, data):
    with tempfile.TemporaryDirectory() as d:
        what, sig, pub = (os.path.join(d, n) for n in ("what", "signature", "public"))
        with open(what, "wb") as f:
            f.write(data)
        openssl("pkeyutl", "-sign", "-inkey", key, "-rawin", "-in", what, "-out", sig)
        openssl("pkey", "-in", key, "-pubout", "-out", pub)
        openssl("pkeyutl", "-verify", "-pubin", "-inkey", pub, "-rawin", "-in", what, "-sigfile", sig)
        with open(sig, "rb") as f:
            return f.read().hex()


def in_a_repository(path):
    at = os.path.dirname(os.path.realpath(path))
    while True:
        if os.path.exists(os.path.join(at, ".git")):
            return True
        if at == os.path.dirname(at):
            return False
        at = os.path.dirname(at)


def digest(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()


def inside(path):
    """The checksum of what is in an .xz."""
    h = hashlib.sha256()
    with lzma.open(path) as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()


def part(p):
    return int(p) if p.isdigit() else 0


def number(name, version):
    """What a version sorts by, in the order of Pogue's github::runtime_newer (wine-pogue) and github::newer (Pogue)."""
    if name == "wine-pogue":
        # (Wine's numbers, a release candidate before its release, then wine-pogue's own number)
        sep = "-pogue" if "-pogue" in version else "-uwp"
        wine, found, n = version.rpartition(sep)
        if not found:
            wine, n = version, "0"
        wine, found, rc = wine.partition("-rc")
        return ([part(p) for p in wine.split(".")], (part(rc) if found else float("inf")), part(n.split(".")[0]))
    numbers, stage = [], None
    for i, piece in enumerate(version.lstrip("v").split("-")):
        low = piece.lower()
        kind = next((k for k, s in enumerate(("alpha", "beta", "pre", "rc")) if i and low.startswith(s)), None)
        if stage is not None:
            stage[1].extend(part(p) for p in piece.split("."))
        elif kind is not None:
            stage = (kind, [x for x in (part(p.lstrip("abcdefghijklmnopqrstuvwxyz")) for p in low.split(".")) if x])
        else:
            numbers.extend(part(p) for p in piece.split("."))
    while numbers and not numbers[-1]:
        numbers.pop()
    # (a release is after every pre-release of it)
    return (numbers, stage if stage is not None else (float("inf"), []))


def verified(public_pem, data, signature):
    with tempfile.TemporaryDirectory() as d:
        what, sig = (os.path.join(d, n) for n in ("what", "signature"))
        with open(what, "wb") as f:
            f.write(data)
        with open(sig, "wb") as f:
            f.write(signature)
        r = subprocess.run(["openssl", "pkeyutl", "-verify", "-pubin", "-inkey", public_pem, "-rawin", "-in", what, "-sigfile", sig],
                           stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        return r.returncode == 0


def read(path, keys):
    with open(path, "rb") as f:
        head, _, body = f.read().partition(b"\n\n")
    lines = head.split(b"\n")
    if lines[0].decode(errors="replace") != HEAD:
        sys.exit("%s: not a signed list" % path)
    signatures = []
    for line in lines[1:]:
        if line.startswith(b"signature "):
            try:
                signatures.append(bytes.fromhex(line[10:].decode("ascii")))
            except ValueError:
                pass
    with tempfile.TemporaryDirectory() as d:
        for i, key in enumerate(keys):
            pub = os.path.join(d, "public%d" % i)
            openssl("pkey", "-in", key, "-pubout", "-out", pub)
            if any(verified(pub, CONTEXT + body, s) for s in signatures):
                return json.loads(body)
    sys.exit("%s: its signature is not one of this key's" % path)


def text(path):
    with open(path, encoding="utf-8") as f:
        t = f.read()
    if not t.strip():
        sys.exit("%s: it is empty" % path)
    return t


def main():
    if len(sys.argv) == 3 and sys.argv[1] == "--public":
        print(public(sys.argv[2]))
        return
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("key")
    p.add_argument("out")
    p.add_argument("--key2")
    p.add_argument("--before")
    p.add_argument("--file", nargs=4, action="append", default=[], metavar=("NAME", "VERSION", "ARCH", "FILE"))
    p.add_argument("--list", action="append", default=[], metavar="FILE")
    p.add_argument("--known", metavar="FILE")
    p.add_argument("--keep", type=int, default=3)
    a = p.parse_args()
    keys = [k for k in (a.key, a.key2) if k]
    for k in keys:
        if in_a_repository(k):
            sys.exit("%s: the key lies in a repository: move it out of there first" % k)

    old = read(a.before, keys) if a.before else {"number": 0, "files": []}
    files = []
    for name, version, arch, path in a.file:
        if name not in NAMES or arch not in ARCHS or not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._+-]*", version):
            sys.exit("--file %s %s %s: not a file Pogue knows" % (name, version, arch))
        files.append({"name": name, "version": version, "arch": arch, "sha256": digest(path), "size": os.path.getsize(path)})
        if path.endswith(".xz"):
            files[-1]["contents"] = inside(path)
    new = {(f["name"], f["version"], f["arch"]) for f in files}
    files += [f for f in old["files"] if (f["name"], f["version"], f["arch"]) not in new]
    files.sort(key=lambda f: (f["name"], f["arch"], number(f["name"], f["version"])), reverse=True)
    kept, count = [], {}
    for f in files:
        n = count[f["name"], f["arch"]] = count.get((f["name"], f["arch"]), 0) + 1
        if n <= a.keep:
            kept.append(f)
    if not any(f["name"] == "pogue" for f in kept):
        sys.exit("there is no Pogue in it: no Pogue would take it")
    lists = {os.path.basename(f): text(f) for f in a.list}
    if a.known:
        json.loads(text(a.known))
        lists["knownapps.json"] = text(a.known)
    now = int(time.time())
    # (it reads as the time, and grows even if the clock went back)
    count_now = max(int(time.strftime("%Y%m%d%H%M%S", time.gmtime(now))), old["number"] + 1)
    body = json.dumps({"format": 1, "number": count_now, "made": now, "files": kept, "lists": lists}, ensure_ascii=False, separators=(",", ":")).encode()
    lines = "".join("signature %s\n" % sign(k, CONTEXT + body) for k in keys)
    whole = ("%s\n%s\n" % (HEAD, lines)).encode() + body
    if len(whole) > MOST:
        sys.exit("it is too large for Pogue to take")
    with open(a.out + ".new", "wb") as f:
        f.write(whole)
    os.replace(a.out + ".new", a.out)
    print("%s: number %d, signed by %s" % (a.out, count_now, ", ".join(public(k) for k in keys)))
    for f in kept:
        print("  %(name)s %(version)s %(arch)s %(sha256)s" % f)
    for n in lists:
        print("  %s" % n)
    missing = [n for n in list(dict(old.get("lists", {}))) if n not in lists]
    if missing:
        print("not in it any more: %s" % ", ".join(missing), file=sys.stderr)


if __name__ == "__main__":
    main()
