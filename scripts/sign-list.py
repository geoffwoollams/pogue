#!/usr/bin/env python3
"""Write the signed list (src/net/signed.rs): what Pogue and all that games run on should be, for computers without internet.

  sign-list.py --public KEY.pem
      only prints the key's public half, as PUBLIC_KEYS in src/net/signed.rs has it

  sign-list.py KEY.pem OUT --before OLD --file NAME VERSION ARCH FILE ... --list FILE ... --known knownapps.json
      KEY.pem    an Ed25519 key (openssl genpkey -algorithm ed25519 -out KEY.pem); --key2 KEY2.pem signs with a second one too
      OUT        the list to write
      --before   the list before this one: its files are kept beside the new ones, and the number goes on from its number
      --file     a released file, as "pogue 1.0.0 x86_64 dist/pogue-x86_64" or "wine-pogue TAG x86_64 FILE" (ARCH: x86_64,
                 aarch64 or any); again for each file
      --list     a list of downloads, by its own file name; again for each
      --keep     how many versions of each file stay in the list (3)

openssl does the signing; the key is read by nothing else."""
import argparse
import hashlib
import json
import os
import re
import subprocess
import sys
import tempfile
import time

HEAD = "pogue-signed-list 1"
CONTEXT = b"pogue signed list 1\n"
ARCHS = ("x86_64", "aarch64", "any")
NAMES = ("pogue", "wine-pogue")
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


def number(version):
    return [int(p) if p.isdigit() else 0 for p in re.split(r"[.-]", version.lstrip("v"))]


def read(path):
    with open(path, "rb") as f:
        head, _, body = f.read().partition(b"\n\n")
    if head.split(b"\n")[0].decode(errors="replace") != HEAD:
        sys.exit("%s: not a signed list" % path)
    return json.loads(body)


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

    old = read(a.before) if a.before else {"number": 0, "files": []}
    files = []
    for name, version, arch, path in a.file:
        if name not in NAMES or arch not in ARCHS or not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._+-]*", version):
            sys.exit("--file %s %s %s: not a file Pogue knows" % (name, version, arch))
        files.append({"name": name, "version": version, "arch": arch, "sha256": digest(path), "size": os.path.getsize(path)})
    new = {(f["name"], f["version"], f["arch"]) for f in files}
    files += [f for f in old["files"] if (f["name"], f["version"], f["arch"]) not in new]
    files.sort(key=lambda f: (f["name"], f["arch"], number(f["version"])), reverse=True)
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
