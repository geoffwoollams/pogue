"""wine-pogue's uwptool.py where the owner's desk gives the files (arcade mode): what it would download from its makers is taken
from the desk instead, and nothing else about it changes. Its own code says which files there are and puts them in place.

  POGUE_UWPTOOL=.../uwptool.py python3 -I desk_tool.py ARGUMENTS...    as uwptool.py; what it lacks is asked for in the folder
                                                                       POGUE_WANTED (arcade/files.rs answers there)
  ... desk_tool.py --table STORE           every file there is: name, version, SHA-256, whether it is here (tabs between)
  ... desk_tool.py --put NAME FILE STORE   puts a file in place that was compared with its SHA-256
  ... desk_tool.py --needs PACKAGE         what a Store app of this package folder runs on, by name
  ... desk_tool.py --files STORE NAME...   name, version, SHA-256 and the file as it was downloaded, or nothing (tabs between)
  ... desk_tool.py --get NAME              downloads one file as it is into the folder POGUE_KEEP

Without POGUE_WANTED it downloads as uwptool.py does, and leaves framework packages and Electron in the folder POGUE_KEEP too, by
their SHA-256: the store has them unpacked only (net/parts.rs gives them to other Pogues).

scripts/make-offline.sh takes table() from here too: a file that is missing in it is missing in both.
"""
import ast, contextlib, fcntl, hashlib, json, os, shutil, sys, time, types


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


def first(uwp):
    """name -> (version, sha256, sources): of each file the one that uwptool.py looks for first"""
    all = {}
    for name, version, sha256, sources in table(uwp):
        all.setdefault(name, (version, sha256, sources))
    for e in uwp.load_downloads():
        # (Windows 3.x's have plain names; DOSBox-X and Electron come as updates)
        if "/" not in e["name"] and e["name"] != "dosbox-x":
            all[e["name"]] = (e["version"], e["sha256"], e["sources"])
    return all


def show(uwp, store):
    for name, (version, sha256, sources) in first(uwp).items():
        if not name.startswith("codec/"):
            print("%s\t%s\t%s\t%d" % (name, version, sha256, here(uwp, name, version, sources, store)))


def digest(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()


class Any:
    """a set that has everything in it"""
    def __contains__(self, x):
        return True


def in_turn(uwp, fetch):
    """uwptool.py's fetch_source, with a file for each process that gets one: several write into the store at once (games that
    start together, the library with what the desk sent), and all of them call it the same. The store is held only while a
    file that came is put in place. uwptool.py by itself holds it while it waits for the file too, and what the desk sends
    before that one couldn't be put in place"""
    stores, lock = [], []

    def release():
        while lock:
            lock.pop().close()

    def hold():
        if not stores or lock:
            return
        try:
            os.makedirs(stores[-1], exist_ok=True)
            f = open(os.path.join(os.path.realpath(stores[-1]), ".lock"), "a")
        except OSError:
            return
        lock.append(f)
        try:
            fcntl.flock(f, fcntl.LOCK_EX)
        except OSError:   # (some network folders have no locks)
            pass

    def fetch_own(url, member, out):
        release()
        own = "%s.%d" % (out, os.getpid())
        try:
            try:
                fetch(url, member, own)
            finally:
                hold()   # (when it fails too: uwptool.py removes out then, which may be another one's)
            os.replace(own, out)
        finally:
            if os.path.exists(own):
                os.remove(own)

    def wrap(function, at_once):
        def one(what, store):
            stores.append(store)
            try:
                if at_once:
                    hold()
                return function(what, store)
            finally:
                release()
                stores.pop()
        return one
    if hasattr(uwp, "store_locks"):
        uwp.store_locks = Any()   # (its own locks, which are the same file)
    for name in ("fetch_clr", "fetch_runtime", "fetch_codec", "import_one"):
        if hasattr(uwp, name):
            setattr(uwp, name, wrap(getattr(uwp, name), name == "import_one"))
    return fetch_own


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
        own = "%s.%d" % (to, os.getpid())
        shutil.copyfile(file, own)
        os.replace(own, to)
        return
    watch(uwp, sha256)

    def fetch(url, member, out):
        shutil.copyfile(file, out)
    uwp.fetch_source = in_turn(uwp, fetch)
    if kind == "framework":
        uwp.download_framework(*key.rsplit("/", 1)[:1], store, key.rsplit("/", 1)[1])
    elif kind == "clr":
        uwp.fetch_clr(key, store)
    else:
        uwp.fetch_runtime(name, store)


def needs(uwp, package):
    all = first(uwp)
    manifest = uwp.read_manifest(uwp.manifest_path(package))
    arch = (uwp.manifest_identity(manifest) or ("", "", "x64"))[2]
    names = [uwp.framework_lookup(name, least)[0] for name, least, _ in uwp.matched_frameworks(package, "/nonexistent") if name]
    out = ["framework/%s/%s" % (name, arch if arch in ("x86", "arm") else "x64") for name in names]
    clr = uwp.clr_app_arch(package)
    if clr:
        out += ["clr/Microsoft.NETCore.App/" + clr, "clr/WinMetadata/any"]
    for name in out:
        if name in all:
            print(name)


def files(uwp, store, names):
    all = first(uwp)
    for name in names:
        if name not in all:
            continue
        version, sha256, sources = all[name]
        kind, _, key = name.partition("/")
        if not key:
            at = os.path.join(win16(), name)
        elif kind == "framework":
            at = os.path.join(os.environ["POGUE_KEEP"], sha256)
        elif kind == "clr":
            at = os.path.join(store, "clr", "%s-%s.nupkg" % (key.replace("/", "-"), version))
        else:
            at = uwp.runtime_path(name, version, store, sources[0][0])
        print("%s\t%s\t%s\t%s" % (name, version, sha256, at if os.path.exists(at) and digest(at) == sha256 else ""))


@contextlib.contextmanager
def alone(folder):
    """held while the folder changes: Pogue itself may be changing it (util::alone)"""
    at = os.path.join(os.path.dirname(folder), "locks")
    try:
        os.makedirs(at, exist_ok=True)
        f = open(os.path.join(at, "given"), "a")
    except OSError:
        yield
        return
    with f:
        try:
            fcntl.flock(f, fcntl.LOCK_EX)
        except OSError:   # (some network folders have no locks)
            pass
        yield


def keep(file, sha256, folder, name="", version=""):
    """a file for others (given.rs, which has the same list): of each name only the last one"""
    os.makedirs(folder, exist_ok=True)
    with alone(folder):
        keep_alone(file, sha256, folder, name, version)


def keep_alone(file, sha256, folder, name, version):
    part = os.path.join(folder, ".%s.%d" % (sha256, os.getpid()))
    shutil.copyfile(file, part)
    os.replace(part, os.path.join(folder, sha256))
    if not name:
        return
    at = os.path.join(folder, "kept.json")
    try:
        with open(at, encoding="utf-8") as f:
            all = json.load(f)
    except (OSError, ValueError):
        all = {}
    before = all.get(name, {}).get("sha256")
    all[name] = {"version": version, "sha256": sha256}
    with open(part, "w", encoding="utf-8") as f:
        json.dump(all, f, indent=2)
    os.replace(part, at)
    if before and before not in [k["sha256"] for k in all.values()]:
        try:
            os.remove(os.path.join(folder, before))
        except OSError:
            pass


def get(uwp, name, folder):
    """one file as it is at its maker's"""
    version, sha256, sources = first(uwp)[name]
    why = "there is no address for it"
    os.makedirs(folder, exist_ok=True)
    out = os.path.join(folder, ".get.%d" % os.getpid())
    try:
        for url, member in sources:
            try:
                uwp.fetch_source(url, member, out)
                if digest(out) == sha256:
                    keep(out, sha256, folder, name, version)
                    return
                why = "its checksum is another one"
            except Exception as e:
                why = str(e)
    finally:
        if os.path.exists(out):
            os.remove(out)
    sys.exit(why)


def keeper(uwp, sums, folder):
    fetch, offers_of, names = uwp.fetch_source, uwp.framework_offers, {}

    def offers(name, arch, *a):
        all = offers_of(name, arch, *a)
        names.update((sha256, ("framework/%s/%s" % (name, arch), version)) for version, sha256, _ in all)
        return all
    uwp.framework_offers = offers
    if hasattr(uwp, "electron_offers"):
        electrons_of = uwp.electron_offers

        def electrons(arch):
            all = electrons_of(arch)
            names.update((sha256, ("electron", version)) for version, sha256, _ in all)
            return all
        uwp.electron_offers = electrons

    def fetch_and_keep(url, member, out):
        fetch(url, member, out)
        sha256 = sums.get((url, member))
        try:
            if (out.endswith(".appx") or names.get(sha256, ("",))[0] == "electron") and digest(out) == sha256:
                keep(out, sha256, folder, *names.get(sha256, ()))
        except (OSError, KeyError, TypeError) as e:
            print("it isn't kept: %s" % e, file=sys.stderr)
    return fetch_and_keep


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
    elif len(sys.argv) == 3 and sys.argv[1] == "--needs":
        os.environ["WINE_NO_RUNTIME_DOWNLOADS"] = "1"
        needs(load(tool)[0], sys.argv[2])
    elif len(sys.argv) > 3 and sys.argv[1] == "--files":
        os.environ["WINE_NO_RUNTIME_DOWNLOADS"] = "1"
        files(load(tool)[0], sys.argv[2], sys.argv[3:])
    elif len(sys.argv) == 3 and sys.argv[1] == "--get":
        get(load(tool)[0], sys.argv[2], os.environ["POGUE_KEEP"])
    else:
        uwp, start = load(tool)
        sys.argv[0] = tool
        if "POGUE_WANTED" in os.environ:
            uwp.fetch_source = in_turn(uwp, Desk(uwp, watch(uwp), os.environ["POGUE_WANTED"]).get)
        elif hasattr(uwp, "fetch_source"):
            uwp.fetch_source = keeper(uwp, watch(uwp), os.environ["POGUE_KEEP"])
        uwp.__dict__["__name__"] = "__main__"
        exec(start, uwp.__dict__)


if __name__ == "__main__":
    main()
