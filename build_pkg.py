#!/usr/bin/env python3
"""Build the .deb, .eopkg, .rpm and .pkg.tar.xz (Arch/CachyOS) packages for copy_launcher.

Zero external tooling required:
- .deb        : pure-Python ar archive (debian-binary + control.tar.xz + data.tar.xz)
- .eopkg      : pure-Python ZIP (metadata.xml + files.xml + install.tar.xz)
- .rpm        : pure-Python binary RPM v3/v4 (lead + signature + immutable header + cpio.gz)
- .pkg.tar.xz : pure-Python Arch Linux / CachyOS alpm package (.PKGINFO + tar.xz payload)

Run AFTER `cargo build --release`. Outputs into dist/.
"""
import gzip
import hashlib
import io
import os
import re
import struct
import sys
import tarfile
import time
import zipfile

ROOT = os.path.dirname(os.path.abspath(__file__))
NAME = "copy_launcher"
APPID = "fr.julien68.CopyLauncher"
DEB_REV = "1"
EOPKG_RELEASE = 1
RPM_RELEASE = "1"
ARCH_PKG_REL = "1"
ARCH_DEB = "amd64"
ARCH_EOPKG = "x86_64"
ARCH_RPM = "x86_64"
ARCH_ALPM = "x86_64"
MAINTAINER = "Julien <julien@depoa.julien68.fr>"
HOMEPAGE = "https://github.com/papycopy/copy_launcher"
SUMMARY_EN = "GTK4 launcher for Windows games (Proton/Wine) with per-game independent prefixes"
SUMMARY_FR = "Lanceur GTK4 de jeux Windows (Proton/Wine) avec préfixes indépendants par jeu"
DESCRIPTION = (
    "Copy Launcher is a modern GTK4 graphical launcher for Windows games (.exe) "
    "running through Proton, UMU-Launcher, or Wine. Each game gets its own isolated "
    "prefix under the configurable data folder (~/.copy_launcher by default). "
    "It scans Steam, Heroic, Lutris, Bottles, and Faugus libraries, fetches French "
    "metadata and 2:3 box art covers (Steam/GOG + offline Steam cache), integrates "
    "an open-source native Linux cheat and console unlocker engine (.CT/JSON, UE4SS, "
    "BepInEx, live memory scanner), and safely syncs save files with Steam."
)
DESCRIPTION_FR = (
    "Copy Launcher est un lanceur graphique GTK4 moderne pour jeux Windows (.exe) "
    "exécutés via Proton, UMU-Launcher ou Wine. Chaque jeu dispose d'un préfixe isolé "
    "sous le dossier de données configurable (~/.copy_launcher par défaut). Il détecte "
    "les bibliothèques Steam, Heroic, Lutris, Bottles et Faugus, récupère les jaquettes "
    "2:3 et métadonnées en français (Steam/GOG + cache local hors-ligne), intègre un "
    "moteur open-source natif Linux de cheats (.CT/JSON, UE4SS, BepInEx, scanner live) "
    "et synchronise les sauvegardes avec Steam."
)
DEPENDS_DEB = "libc6, libgcc-s1, libgtk-4-1, curl, ca-certificates, unzip"
RPM_GTK_REQUIRE = "(gtk4 or libgtk-4-1 or gtk+4.0)"
EOPKG_RUNTIME_DEPS = ["libgtk-4", "curl", "unzip"]
ARCH_RUNTIME_DEPS = ["gtk4", "curl", "unzip"]


def read_version():
    with open(os.path.join(ROOT, "Cargo.toml"), encoding="utf-8") as f:
        m = re.search(r'^version\s*=\s*"([^"]+)"', f.read(), re.M)
    if not m:
        sys.exit("version introuvable dans Cargo.toml")
    return m.group(1)


VERSION = read_version()
BIN = os.path.join(ROOT, "target", "release", NAME)
DIST = os.path.join(ROOT, "dist")

FIXED_MTIME = 1798329600  # Fixed timestamp for deterministic builds


def payload():
    files = {
        f"usr/bin/{NAME}": (BIN, 0o755, "executable"),
        f"usr/share/applications/{NAME}.desktop": (
            os.path.join(ROOT, f"{NAME}.desktop"), 0o644, "data"),
        f"usr/share/metainfo/{APPID}.metainfo.xml": (
            os.path.join(ROOT, f"{APPID}.metainfo.xml"), 0o644, "data"),
        f"usr/share/licenses/{NAME}/LICENSE": (
            os.path.join(ROOT, "LICENSE"), 0o644, "data"),
        f"usr/share/doc/{NAME}/README.md": (
            os.path.join(ROOT, "README.md"), 0o644, "doc"),
        f"usr/share/pixmaps/{NAME}.png": (
            os.path.join(ROOT, "icons", f"{NAME}-256.png"), 0o644, "data"),
    }
    for px in (24, 32, 48, 64, 128, 256):
        files[f"usr/share/icons/hicolor/{px}x{px}/apps/{NAME}.png"] = (
            os.path.join(ROOT, "icons", f"{NAME}-{px}.png"), 0o644, "data")
    return files


def _wrap(text, width=70):
    words, line, lines = text.split(), "", []
    for w in words:
        if len(line) + len(w) + 1 > width:
            lines.append(line)
            line = w
        else:
            line = (line + " " + w).strip()
    if line:
        lines.append(line)
    return lines


def _tar_xz(entries):
    """entries: [(name, mode, data)] -> tar.xz bytes (regular files only)."""
    buf = io.BytesIO()
    with tarfile.open(fileobj=buf, mode="w:xz") as tar:
        for name, mode, data in entries:
            info = tarfile.TarInfo(name)
            info.size = len(data)
            info.mode = mode
            info.uid = 0
            info.gid = 0
            info.uname = "root"
            info.gname = "root"
            info.mtime = FIXED_MTIME
            tar.addfile(info, io.BytesIO(data))
    return buf.getvalue()


# --------------------------------------------------------------------------- #
# DEB (ar archive: debian-binary + control.tar.xz + data.tar.xz)              #
# --------------------------------------------------------------------------- #
def _ar_member(name, data):
    hdr = (name + "/").encode().ljust(16)
    hdr += str(FIXED_MTIME).encode().ljust(12)
    hdr += b"0".ljust(6)
    hdr += b"0".ljust(6)
    hdr += b"100644".ljust(8)
    hdr += str(len(data)).encode().ljust(10)
    hdr += b"`\n"
    out = hdr + data
    if len(data) % 2:
        out += b"\n"
    return out


def build_deb(files):
    data_entries = []
    md5sums = []
    for dest, (src, mode, _t) in sorted(files.items()):
        with open(src, "rb") as fp:
            data = fp.read()
        data_entries.append(("./" + dest, mode, data))
        md5sums.append(f"{hashlib.md5(data).hexdigest()}  {dest}")
    data_tar = _tar_xz(data_entries)

    installed_kb = sum(len(d) for _n, _m, d in data_entries) // 1024
    deb_ver = VERSION.replace("-", "~")
    control = (
        f"Package: {NAME}\n"
        f"Version: {deb_ver}-{DEB_REV}\n"
        "Section: games\n"
        "Priority: optional\n"
        f"Architecture: {ARCH_DEB}\n"
        f"Depends: {DEPENDS_DEB}\n"
        f"Installed-Size: {installed_kb}\n"
        f"Maintainer: {MAINTAINER}\n"
        f"Homepage: {HOMEPAGE}\n"
        f"Description: {SUMMARY_EN}\n"
        + "".join(f" {line}\n" for line in _wrap(DESCRIPTION))
    ).encode("utf-8")
    control_tar = _tar_xz([
        ("./control", 0o644, control),
        ("./md5sums", 0o644, ("\n".join(md5sums) + "\n").encode("utf-8")),
    ])

    out_deb = os.path.join(DIST, f"{NAME}_{VERSION}-{DEB_REV}_{ARCH_DEB}.deb")
    with open(out_deb, "wb") as f:
        f.write(b"!<arch>\n")
        f.write(_ar_member("debian-binary", b"2.0\n"))
        f.write(_ar_member("control.tar.xz", control_tar))
        f.write(_ar_member("data.tar.xz", data_tar))
    return out_deb


# --------------------------------------------------------------------------- #
# EOPKG (ZIP: metadata.xml + files.xml + install.tar.xz)                      #
# --------------------------------------------------------------------------- #
def build_eopkg(files):
    installed_size = sum(os.path.getsize(src) for src, _m, _t in files.values())

    tar_entries = []
    parts = ["<Files>"]
    for dest, (src, mode, ftype) in sorted(files.items()):
        with open(src, "rb") as fp:
            data = fp.read()
        tar_entries.append((dest, mode, data))
        parts.append(
            "  <File>\n"
            f"    <Path>{dest}</Path>\n"
            f"    <Type>{ftype}</Type>\n"
            f"    <Size>{len(data)}</Size>\n"
            "    <Uid>0</Uid>\n"
            "    <Gid>0</Gid>\n"
            f"    <Mode>{mode:04o}</Mode>\n"
            f"    <Hash>{hashlib.sha1(data).hexdigest()}</Hash>\n"
            "  </File>"
        )
    parts.append("</Files>")
    files_xml = "\n".join(parts) + "\n"
    tar_bytes = _tar_xz(tar_entries)

    deps_xml = ""
    if EOPKG_RUNTIME_DEPS:
        deps_xml = "        <RuntimeDependencies>\n" + "".join(
            f"            <Dependency>{d}</Dependency>\n" for d in EOPKG_RUNTIME_DEPS
        ) + "        </RuntimeDependencies>\n"

    metadata_xml = f"""<PISI>
    <Source>
        <Name>{NAME}</Name>
        <Homepage>{HOMEPAGE}</Homepage>
        <Packager>
            <Name>Julien</Name>
            <Email>julien@depoa.julien68.fr</Email>
        </Packager>
    </Source>
    <Package>
        <Name>{NAME}</Name>
        <Summary xml:lang="en">{SUMMARY_EN}</Summary>
        <Description xml:lang="en">{DESCRIPTION}</Description>
        <Summary xml:lang="fr">{SUMMARY_FR}</Summary>
        <Description xml:lang="fr">{DESCRIPTION_FR}</Description>
        <PartOf>games</PartOf>
        <License>GPL-3.0-or-later</License>
{deps_xml}        <History>
            <Update release="{EOPKG_RELEASE}">
                <Date>2026-12-28</Date>
                <Version>{VERSION.replace("-", "_")}</Version>
                <Comment>Copy Launcher {VERSION} : switch Main/Testing, moteur open-source de cheats Linux (.CT/JSON, UE4SS, BepInEx, scanner live) et auto-updater SHA-256.</Comment>
                <Name>Julien</Name>
                <Email>julien@depoa.julien68.fr</Email>
            </Update>
        </History>
        <BuildHost>solus-local</BuildHost>
        <Distribution>Solus</Distribution>
        <DistributionRelease>1</DistributionRelease>
        <Architecture>{ARCH_EOPKG}</Architecture>
        <InstalledSize>{installed_size}</InstalledSize>
        <PackageFormat>1.2</PackageFormat>
        <Source>
            <Name>{NAME}</Name>
            <Homepage>{HOMEPAGE}</Homepage>
            <Packager>
                <Name>Julien</Name>
                <Email>julien@depoa.julien68.fr</Email>
            </Packager>
        </Source>
    </Package>
</PISI>
"""
    out_eopkg = os.path.join(
        DIST, f"{NAME}-{VERSION}-{EOPKG_RELEASE}-1-{ARCH_EOPKG}.eopkg")
    with zipfile.ZipFile(out_eopkg, "w", zipfile.ZIP_DEFLATED) as z:
        z.writestr("metadata.xml", metadata_xml)
        z.writestr("files.xml", files_xml)
        z.writestr("install.tar.xz", tar_bytes)
    return out_eopkg, installed_size


# --------------------------------------------------------------------------- #
# ARCH / CACHYOS (.pkg.tar.xz: .PKGINFO + POSIX tar.xz payload)               #
# --------------------------------------------------------------------------- #
def build_arch_pkg(files):
    installed_size = sum(os.path.getsize(src) for src, _m, _t in files.values())
    alpm_ver = VERSION.replace("-", "_")
    pkginfo_lines = [
        "# Generated by Copy Launcher build_pkg.py",
        f"pkgname = {NAME}",
        f"pkgbase = {NAME}",
        f"pkgver = {alpm_ver}-{ARCH_PKG_REL}",
        f"pkgdesc = {SUMMARY_EN}",
        f"url = {HOMEPAGE}",
        f"builddate = {FIXED_MTIME}",
        f"packager = {MAINTAINER}",
        f"size = {installed_size}",
        f"arch = {ARCH_ALPM}",
        "license = GPL-3.0-or-later",
    ]
    for dep in ARCH_RUNTIME_DEPS:
        pkginfo_lines.append(f"depend = {dep}")
    pkginfo_lines.extend([
        "optdepend = wine: fallback Windows runtime when Proton is not installed",
        "optdepend = umu-launcher: run Proton inside the unified Steam Linux Runtime",
        "optdepend = mangohud: in-game FPS and frametime overlay",
        "optdepend = gamemode: Feral GameMode CPU governor integration",
    ])
    pkginfo_bytes = ("\n".join(pkginfo_lines) + "\n").encode("utf-8")

    entries = [(".PKGINFO", 0o644, pkginfo_bytes)]
    for dest, (src, mode, _t) in sorted(files.items()):
        with open(src, "rb") as fp:
            entries.append((dest, mode, fp.read()))

    out_arch = os.path.join(
        DIST, f"{NAME}-{VERSION}-{ARCH_PKG_REL}-{ARCH_ALPM}.pkg.tar.xz")
    with open(out_arch, "wb") as f:
        f.write(_tar_xz(entries))
    return out_arch, installed_size


# --------------------------------------------------------------------------- #
# RPM (.rpm binary format: lead + signature header + header + cpio.gz)        #
# --------------------------------------------------------------------------- #
_RPM_INT16, _RPM_INT32 = 3, 4
_RPM_STRING, _RPM_BIN, _RPM_STRING_ARRAY, _RPM_I18NSTRING = 6, 7, 8, 9
_RPM_SENSE_GREATER, _RPM_SENSE_EQUAL = 0x04, 0x08
RPM_MTIME = FIXED_MTIME
RPM_FILEDIGEST_ALGO = 8  # SHA256


def _pad(n, align):
    return (-n) % align


def _rpm_header(entries, region_tag):
    store = bytearray()
    index = []
    for tag, typ, value in sorted(entries, key=lambda e: e[0]):
        if typ == _RPM_INT16:
            store += b"\0" * _pad(len(store), 2)
            off = len(store)
            vals = value if isinstance(value, list) else [value]
            for v in vals:
                store += struct.pack(">H", v)
            index.append((tag, typ, off, len(vals)))
        elif typ == _RPM_INT32:
            store += b"\0" * _pad(len(store), 4)
            off = len(store)
            vals = value if isinstance(value, list) else [value]
            for v in vals:
                store += struct.pack(">I", v & 0xFFFFFFFF)
            index.append((tag, typ, off, len(vals)))
        elif typ == _RPM_BIN:
            off = len(store)
            store += value
            index.append((tag, typ, off, len(value)))
        elif typ in (_RPM_STRING, _RPM_I18NSTRING):
            off = len(store)
            store += value.encode() + b"\0"
            index.append((tag, typ, off, 1))
        elif typ == _RPM_STRING_ARRAY:
            off = len(store)
            for s in value:
                store += s.encode() + b"\0"
            index.append((tag, typ, off, len(value)))
        else:
            raise ValueError(f"unsupported rpm header type {typ}")

    nindex = len(index) + 1
    trailer_off = len(store)
    store += struct.pack(">IIiI", region_tag, _RPM_BIN, -nindex * 16, 16)
    index.insert(0, (region_tag, _RPM_BIN, trailer_off, 16))

    head = (b"\x8e\xad\xe8\x01" + b"\0\0\0\0"
            + struct.pack(">II", nindex, len(store)))
    idx = b"".join(struct.pack(">IIII", *e) for e in index)
    return head + idx + bytes(store)


def _cpio_newc(entries):
    out = bytearray()
    for ino, (path, mode, data) in enumerate(entries, start=1):
        name = path.encode() + b"\0"
        fields = (ino, mode, 0, 0, 1, RPM_MTIME, len(data), 0, 0, 0, 0, len(name), 0)
        out += b"070701" + b"".join(b"%08X" % (f & 0xFFFFFFFF) for f in fields)
        out += name
        out += b"\0" * _pad(110 + len(name), 4)
        out += data
        out += b"\0" * _pad(len(data), 4)
    trailer = b"TRAILER!!!\0"
    fields = (0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, len(trailer), 0)
    out += b"070701" + b"".join(b"%08X" % (f & 0xFFFFFFFF) for f in fields)
    out += trailer
    out += b"\0" * _pad(110 + len(trailer), 4)
    return bytes(out)


def _rpm_entries(files):
    out = []
    for dest, (src, mode, _t) in sorted(files.items()):
        with open(src, "rb") as fp:
            data = fp.read()
        dirname, base = ("/" + dest).rsplit("/", 1)
        out.append((dirname + "/", base, 0o100000 | mode, data))
    return out


def build_rpm(files):
    entries = _rpm_entries(files)

    payload_files = [
        ("." + dirname + base, mode, data)
        for dirname, base, mode, data in entries
    ]
    cpio = _cpio_newc(payload_files)
    payload_gz = gzip.compress(cpio, 9)
    installed_size = sum(len(data) for _d, _b, _m, data in entries)

    dirnames = sorted({dirname for dirname, _b, _m, _d in entries})
    dirindex = {d: i for i, d in enumerate(dirnames)}
    rpm_ver = VERSION.replace("-", "~")

    header = [
        (100, _RPM_STRING_ARRAY, ["C"]),
        (1000, _RPM_STRING, NAME),
        (1001, _RPM_STRING, rpm_ver),
        (1002, _RPM_STRING, RPM_RELEASE),
        (1004, _RPM_I18NSTRING, SUMMARY_EN),
        (1005, _RPM_I18NSTRING, DESCRIPTION),
        (1006, _RPM_INT32, int(time.time())),
        (1007, _RPM_STRING, "linuxon-build"),
        (1009, _RPM_INT32, installed_size),
        (1014, _RPM_STRING, "GPL-3.0-or-later"),
        (1015, _RPM_STRING, MAINTAINER),
        (1016, _RPM_I18NSTRING, "Applications/Games"),
        (1020, _RPM_STRING, HOMEPAGE),
        (1021, _RPM_STRING, "linux"),
        (1022, _RPM_STRING, ARCH_RPM),
        (1044, _RPM_STRING, f"{NAME}-{rpm_ver}-{RPM_RELEASE}.src.rpm"),
        (1064, _RPM_STRING, "4.20.1"),
        (1122, _RPM_STRING, ""),
        (5062, _RPM_STRING, "utf-8"),
        (1047, _RPM_STRING_ARRAY, [NAME, f"{NAME}({ARCH_RPM})"]),
        (1112, _RPM_INT32, [_RPM_SENSE_EQUAL, _RPM_SENSE_EQUAL]),
        (1113, _RPM_STRING_ARRAY, [f"{rpm_ver}-{RPM_RELEASE}"] * 2),
        (1048, _RPM_INT32, [
            0, 0, 0,
            0x02 | _RPM_SENSE_EQUAL,
            0x02 | _RPM_SENSE_EQUAL,
        ]),
        (1049, _RPM_STRING_ARRAY, [
            RPM_GTK_REQUIRE,
            "curl",
            "unzip",
            "rpmlib(CompressedFileNames)",
            "rpmlib(FileDigests)",
        ]),
        (1050, _RPM_STRING_ARRAY, ["", "", "", "3.0.4-1", "4.6.0-1"]),
        (5011, _RPM_INT32, RPM_FILEDIGEST_ALGO),
        (5092, _RPM_STRING_ARRAY, [hashlib.sha256(payload_gz).hexdigest()]),
        (5093, _RPM_INT32, RPM_FILEDIGEST_ALGO),
        (5097, _RPM_STRING_ARRAY, [hashlib.sha256(cpio).hexdigest()]),
        (1028, _RPM_INT32, [len(e[3]) for e in entries]),
        (1030, _RPM_INT16, [e[2] for e in entries]),
        (1031, _RPM_INT32, [0] * len(entries)),
        (1032, _RPM_INT32, [0] * len(entries)),
        (1033, _RPM_INT16, [0] * len(entries)),
        (1034, _RPM_INT32, [RPM_MTIME] * len(entries)),
        (1035, _RPM_STRING_ARRAY, [
            hashlib.sha256(data).hexdigest() for _d, _b, _m, data in entries
        ]),
        (1036, _RPM_STRING_ARRAY, [""] * len(entries)),
        (1037, _RPM_INT32, [0] * len(entries)),
        (1039, _RPM_STRING_ARRAY, ["root"] * len(entries)),
        (1040, _RPM_STRING_ARRAY, ["root"] * len(entries)),
        (1045, _RPM_INT32, [0xFFFFFFFF] * len(entries)),
        (1095, _RPM_INT32, [0] * len(entries)),
        (1096, _RPM_INT32, list(range(1, len(entries) + 1))),
        (1116, _RPM_INT32, [dirindex[e[0]] for e in entries]),
        (1117, _RPM_STRING_ARRAY, [e[1] for e in entries]),
        (1118, _RPM_STRING_ARRAY, dirnames),
        (1124, _RPM_STRING, "cpio"),
        (1125, _RPM_STRING, "gzip"),
        (1126, _RPM_STRING, "9"),
        (1132, _RPM_STRING, f"{ARCH_RPM}-linux"),
    ]
    main_header = _rpm_header(header, 63)

    signed = main_header + payload_gz
    signature = _rpm_header([
        (269, _RPM_STRING, hashlib.sha1(main_header).hexdigest()),
        (273, _RPM_STRING, hashlib.sha256(main_header).hexdigest()),
        (1000, _RPM_INT32, len(signed)),
        (1004, _RPM_BIN, hashlib.md5(signed).digest()),
        (1007, _RPM_INT32, len(cpio)),
        (1008, _RPM_BIN, b"\0" * 4128),
    ], 62)
    signature += b"\0" * _pad(len(signature), 8)

    lead = (
        b"\xed\xab\xee\xdb"
        + b"\x03\x00"
        + struct.pack(">H", 0)
        + struct.pack(">H", 1)
        + f"{NAME}-{VERSION}-{RPM_RELEASE}".encode()[:65].ljust(66, b"\0")
        + struct.pack(">H", 1)
        + struct.pack(">H", 5)
        + b"\0" * 16
    )
    out_rpm = os.path.join(DIST, f"{NAME}-{VERSION}-{RPM_RELEASE}.{ARCH_RPM}.rpm")
    with open(out_rpm, "wb") as f:
        f.write(lead + signature + signed)
    return out_rpm, installed_size


def main():
    if not os.path.exists(BIN):
        sys.exit(f"missing release binary: {BIN} — run `cargo build --release` first")
    os.makedirs(DIST, exist_ok=True)
    files = payload()
    for dest, (src, _m, _t) in files.items():
        if not os.path.exists(src):
            sys.exit(f"missing payload source: {src} (dest {dest})")

    deb = build_deb(files)
    eopkg, inst = build_eopkg(files)
    rpm, rpm_inst = build_rpm(files)
    arch_pkg, arch_inst = build_arch_pkg(files)
    print(f"binary : {BIN} ({os.path.getsize(BIN)} B)")
    print(f"deb    : {deb} ({os.path.getsize(deb)} B)")
    print(f"eopkg  : {eopkg} ({os.path.getsize(eopkg)} B, installed {inst} B)")
    print(f"rpm    : {rpm} ({os.path.getsize(rpm)} B, installed {rpm_inst} B)")
    print(f"arch   : {arch_pkg} ({os.path.getsize(arch_pkg)} B, installed {arch_inst} B)")


if __name__ == "__main__":
    main()
