#!/usr/bin/env python3
"""backup/: the second copy of the signed list and what goes with it, which Pogue, Pogue Manager and the runners ask when
pogue-data gives nothing.

  backup.py POGUE_DATA            fills backup/ from this checkout of pogue-data
  backup.py POGUE_DATA --check    says whether both are the same, and whether the list is signed by one of the keys that
                                  src/net/signed.rs has (--key HEX: by this one instead)

--into FOLDER takes the place of backup/.
No pictures: they are in pogue-data only. openssl checks the signature."""
import argparse
import os
import re
import subprocess
import sys
import tempfile

FILES = ("signed.txt", "knownapps.json", "downloads.txt", "downloads_runners.txt", "downloads_patches.txt",
         "downloads_waydroid.txt", "patches/xbox360.tar.gz")
HEAD = b"pogue-signed-list 1"
CONTEXT = b"pogue signed list 1\n"
TOP = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def keys():
    with open(os.path.join(TOP, "src", "net", "signed.rs"), encoding="utf-8") as f:
        block = re.search(r"pub const PUBLIC_KEYS\b[^=]*=(.*?);", f.read(), re.S)
    found = re.findall(r'"([0-9a-f]{64})"', block.group(1)) if block else []
    if not found:
        sys.exit("src/net/signed.rs has no public keys")
    return found


def is_signed(path, public):
    """Whether the list at this path is signed by one of these keys."""
    with open(path, "rb") as f:
        head, _, body = f.read().partition(b"\n\n")
    lines = head.split(b"\n")
    if lines[0] != HEAD:
        return False
    signatures = [bytes.fromhex(l[10:].decode()) for l in lines[1:] if re.fullmatch(rb"signature [0-9a-f]{128}", l)]
    with tempfile.TemporaryDirectory() as d:
        what, sig, pub = (os.path.join(d, n) for n in ("what", "signature", "public"))
        with open(what, "wb") as f:
            f.write(CONTEXT + body)
        for key in public:
            with open(pub, "wb") as f:
                f.write(bytes.fromhex("302a300506032b6570032100" + key))
            for s in signatures:
                with open(sig, "wb") as f:
                    f.write(s)
                r = subprocess.run(["openssl", "pkeyutl", "-verify", "-pubin", "-keyform", "DER", "-inkey", pub, "-rawin", "-in", what, "-sigfile", sig],
                                   stdout=subprocess.PIPE, stderr=subprocess.PIPE)
                if r.returncode == 0:
                    return True
    return False


def read(path):
    try:
        with open(path, "rb") as f:
            return f.read()
    except FileNotFoundError:
        return None


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("data", metavar="POGUE_DATA")
    p.add_argument("--check", action="store_true")
    p.add_argument("--key", metavar="HEX", action="append")
    p.add_argument("--into", metavar="FOLDER", default=os.path.join(TOP, "backup"), help="instead of backup/")
    a = p.parse_args()
    public = a.key or keys()
    from_ = {n: read(os.path.join(a.data, n)) for n in FILES}
    missing = [n for n, data in from_.items() if data is None]
    if missing:
        sys.exit("%s has no %s" % (a.data, ", ".join(missing)))
    signed = is_signed(os.path.join(a.data, "signed.txt"), public)
    if not a.check:
        # (a copy nobody takes isn't worth publishing)
        if not signed:
            sys.exit("%s: signed.txt isn't signed by one of the keys" % a.data)
        for n, data in from_.items():
            to = os.path.join(a.into, n)
            os.makedirs(os.path.dirname(to), exist_ok=True)
            with open(to + ".new", "wb") as f:
                f.write(data)
            os.replace(to + ".new", to)
        print("%s: %d files from %s" % (a.into, len(from_), a.data))
        return
    wrong = []
    for n, data in from_.items():
        have = read(os.path.join(a.into, n))
        if have != data:
            wrong.append("%s: %s" % (n, "not in the copy" if have is None else "not the same"))
    for at, _, files in os.walk(a.into):
        for f in files:
            n = os.path.relpath(os.path.join(at, f), a.into)
            if n not in FILES:
                wrong.append("%s: doesn't belong in the copy" % n)
    if not signed:
        wrong.append("signed.txt: not signed by one of the keys")
    for line in wrong:
        print(line)
    if wrong:
        sys.exit(1)
    print("the copy is the same as %s, and the list is signed" % a.data)


if __name__ == "__main__":
    main()
