"""wine-pogue's uwptool.py where the owner's desk gives the files (arcade mode): what it would download from its makers is taken
from the desk instead, and nothing else about it changes. Its own code says which files there are and puts them in place.

  POGUE_UWPTOOL=.../uwptool.py python3 -I desk_tool.py ARGUMENTS...    as uwptool.py; what it lacks is asked for in the folder
                                                                       POGUE_WANTED (arcade/files.rs answers there)
  ... desk_tool.py --table STORE           every file there is: name, version, SHA-256, whether it is here (tabs between)
  ... desk_tool.py --put NAME FILE STORE   puts a file in place that was compared with its SHA-256

scripts/make-offline.sh takes table() from here too: a file that is missing in it is missing in both.
"""
import ast, hashlib, os, shutil, sys, time, types


def load(tool):
    """uwptool.py as a module, and the part of it that runs when it is started"""
    with open(tool, encoding="utf-8") as f:
        tree = ast.parse(f.read(), tool)

    def starts(n):
        return isinstance(n, ast.If) and any(isinstance(x, ast.Name) and x.id == "__name__" for x in ast.walk(n.test))
    m = types.ModuleType("uwptool", ast.get_docstring(tree))
    m.__file__ = tool
    sys.modules["uwptool"] = m
    exec(compile(ast.Module([n for n in tree.body if not starts(n)], []), tool, "exec"), m.__dict__)
    return m, compile(ast.Module([n for n in tree.body if starts(n)], []), tool, "exec")


def table(uwp):
    """(name, version, sha256, sources) of all that wine-pogue downloads, by the names of its downloads.txt; of a name that is
    there twice, the one it looks for first comes first. Not what is in downloads.txt only: that names itself"""
    out = []

    def add(name, offers):
        out.extend((name, version, sha256, sources) for version, sha256, sources in offers)
    for name in sorted(uwp.framework_names()):
        for arch in ("x64", "x86", "arm"):
            add("framework/%s/%s" % (name, arch), uwp.framework_offers(name, arch))
    for key in sorted(uwp.CLR_DOWNLOADS):
        add("clr/" + key, uwp.clr_offers(key))
    for name in sorted(uwp.runtime_table()) if hasattr(uwp, "runtime_table") else []:
        add(name, uwp.runtime_offers(name))
    for name in sorted(uwp.CODEC_DOWNLOADS) if hasattr(uwp, "CODEC_DOWNLOADS") else []:
        add("codec/" + name, uwp.codec_offers(name))
    return out


def win16():
    """where Wine keeps the Windows 3.x runtimes it downloaded, by their names in downloads.txt"""
    return os.path.join(os.environ.get("XDG_CACHE_HOME") or os.path.expanduser("~/.cache"), "wine", "win16")


def here(uwp, name, version, sources, store):
    kind, _, key = name.partition("/")
    if kind == "framework":
        name, arch = key.rsplit("/", 1)
        have = uwp.stored_version(store, name, arch)
        return bool(have) and uwp.version_key(have) >= uwp.version_key(version)
    if kind == "clr":
        return os.path.exists(os.path.join(store, "clr", "%s-%s.nupkg" % (key.replace("/", "-"), version)))
    if not key:
        return os.path.exists(os.path.join(win16(), name))
    return os.path.exists(uwp.runtime_path(name, version, store, sources[0][0]))


def show(uwp, store):
    first = {}
    for name, version, sha256, sources in table(uwp):
        first.setdefault(name, (version, sha256, sources))
    for e in uwp.load_downloads():
        # (Windows 3.x's have plain names; DOSBox-X and Electron come as updates)
        if "/" not in e["name"] and e["name"] != "dosbox-x":
            first[e["name"]] = (e["version"], e["sha256"], e["sources"])
    for name, (version, sha256, sources) in first.items():
        if not name.startswith("codec/"):
            print("%s\t%s\t%s\t%d" % (name, version, sha256, here(uwp, name, version, sources, store)))


def digest(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()


OFFERS = ("framework_offers", "clr_offers", "runtime_offers", "codec_offers", "electron_offers")


def watch(uwp, only=None):
    """remember which file is at which address, as uwptool.py looks for them. only: no other file than this one"""
    sums = {}

    def of(offers_of):
        def offers(*a):
            all = [o for o in offers_of(*a) if only in (None, o[1])]
            for _, sha256, sources in all:
                for url, member in sources:
                    sums[url, member] = sha256
            return all
        return offers
    for name in OFFERS:
        if hasattr(uwp, name):
            setattr(uwp, name, of(getattr(uwp, name)))
    return sums


def put(uwp, name, file, store):
    sha256 = digest(file)
    kind, _, key = name.partition("/")
    if not key:
        if not any(e["name"] == name and e["sha256"] == sha256 for e in uwp.load_downloads()):
            sys.exit("not in the list")
        os.makedirs(win16(), exist_ok=True)
        to = os.path.join(win16(), name)
        shutil.copyfile(file, to + ".part")
        os.replace(to + ".part", to)
        return
    watch(uwp, sha256)

    def fetch(url, member, out):
        shutil.copyfile(file, out)
    uwp.fetch_source = fetch
    if kind == "framework":
        uwp.download_framework(*key.rsplit("/", 1)[:1], store, key.rsplit("/", 1)[1])
    elif kind == "clr":
        uwp.fetch_clr(key, store)
    else:
        uwp.fetch_runtime(name, store)


class Desk:
    """asks for files, by putting their names into a folder where the library sees them"""
    # seconds: for a word from the library; for one from the desk; for a file that comes no further
    NOBODY, SILENT, STUCK = 10, 60, 120

    def __init__(self, uwp, sums, folder):
        self.sums, self.folder, self.fetch, self.refused = sums, folder, getattr(uwp, "fetch_source", None), {}

    def get(self, url, member, out):
        sha256 = self.sums.get((url, member))
        # (OpenH264 comes from Cisco itself, wherever it goes)
        if url.startswith("https://ciscobinary.openh264.org/"):
            return self.fetch(url, member, out)
        if not sha256:
            raise OSError("the owner's desk isn't asked for this")
        if sha256 in self.refused:
            why = self.refused[sha256]
        else:
            why = self.refused[sha256] = self.ask(sha256, out)
        if why == "away" and os.environ.get("POGUE_OWN_DOWNLOADS") == "1":
            return self.fetch(url, member, out)
        if why:
            raise OSError("the owner's desk: " + why)

    def ask(self, sha256, out):
        """None: it is in out. Otherwise why not"""
        ask, got, said = (os.path.join(self.folder, sha256 + e) for e in ("", ".file", ".said"))
        begun = moved = time.monotonic()
        last = None
        try:
            os.makedirs(self.folder, exist_ok=True)
            while True:
                with open(ask, "w"):   # again and again: one that nobody waits for is forgotten
                    pass
                if os.path.exists(got):
                    shutil.copyfile(got, out)
                    return None
                try:
                    with open(said) as f:
                        word = f.read().strip()
                except OSError:
                    word = None
                now = time.monotonic()
                if word != last:
                    last, moved = word, now
                if word and word.startswith("no"):
                    return word
                if word is None and now - begun > self.NOBODY:
                    return "away"
                if word == "waiting" and now - moved > self.SILENT:
                    return "away"
                if now - moved > self.STUCK:
                    return "away"
                time.sleep(0.3)
        except OSError as e:
            return str(e)
        finally:
            if os.path.exists(ask):
                os.remove(ask)


def main():
    tool = os.environ["POGUE_UWPTOOL"]
    if len(sys.argv) == 3 and sys.argv[1] == "--table":
        os.environ["WINE_NO_RUNTIME_DOWNLOADS"] = "1"
        show(load(tool)[0], sys.argv[2])
    elif len(sys.argv) == 5 and sys.argv[1] == "--put":
        os.environ["WINE_NO_RUNTIME_DOWNLOADS"] = "1"
        put(load(tool)[0], *sys.argv[2:])
    else:
        uwp, start = load(tool)
        sys.argv[0] = tool
        uwp.fetch_source = Desk(uwp, watch(uwp), os.environ["POGUE_WANTED"]).get
        uwp.__dict__["__name__"] = "__main__"
        exec(start, uwp.__dict__)


if __name__ == "__main__":
    main()
