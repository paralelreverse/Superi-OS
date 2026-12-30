#!/usr/bin/env python3
"""The slow parts of the image, built side by side and kept until something in them changes.

build-parts.py list                 the parts as JSON, for the workflow
build-parts.py key PART             changes when the part has to be built again
build-parts.py build PART FILE      builds it and packs the result
build-parts.py stages               the stages that come ready made
build-parts.py containerfile        the Containerfile without the stages that come ready made
"""
import hashlib, json, os, re, subprocess, sys, time

FEDORA = os.environ.get("FEDORA_VERSION", "45")
SOURCES = ["ultima-apps", "ultima-security", "ultima-search", "ultima-shell", "ultima-ai", "ultima-settings"]
WALLPAPER = "ultima-image/files/system/usr/share/backgrounds/ultima"
# part: (stage in the Containerfile, what of it, files it is made from, paths in the result)
PARTS = {
    "rust-services": ("rust-builder", " ".join(SOURCES), [*SOURCES, WALLPAPER], ["out"]),
    "rust-calendar-clock": ("rust-builder", "cosmic-ext-calendar cosmic-ext-clock", [*SOURCES, WALLPAPER], ["out"]),
    "rust-files-photos": ("rust-builder", "cosmic-files ultima-photos", [*SOURCES, WALLPAPER], ["out"]),
    "rust-player-settings": ("rust-builder", "cosmic-player cosmic-settings", [*SOURCES, WALLPAPER], ["out"]),
    "rust-store-backup-music": ("rust-builder", "cosmic-store ultima-backup ultima-music", [*SOURCES, WALLPAPER], ["out"]),
    "llama": ("llama", "", ["ultima-image/build/whisper-once.sh"], ["out", "voice"]),
    "android": ("android", "", ["ultima-android"], ["out"]),
    "models": ("models", "", ["ultima-image/build/models.sha256"], ["out"]),
    "flatpaks": ("flatpaks", "", ["ultima-image/files/flatpak"], ["var/lib/flatpak"]),
    "panel": ("panel", "", ["ultima-image/build/panel-focus.py"], ["out"]),
    "comp": ("comp", "", ["ultima-image/build/comp-blur.py"], ["out"]),
    "terminal": ("terminal", "", ["ultima-image/build/term-close.py"], ["out"]),
    "nvidia-kmod": ("nvidia-kmod", "", [], ["rpms"]),
    "wl-kmod": ("wl-kmod", "", [], ["wl"]),
}


def stages():
    """The text before the first stage, then name: text of each stage."""
    head, found, name = "", {}, None
    for line in open("ultima-image/Containerfile", encoding="utf-8"):
        if m := re.match(r"FROM \S+ AS (\S+)", line):
            name = m[1]
            found[name] = ""
        if name:
            found[name] += line
        else:
            head += line
    return head, found


def run(*args, **more):
    return subprocess.run(args, check=True, text=True, stdout=subprocess.PIPE, **more).stdout.strip()


def key(part):
    stage, only, files, _ = PARTS[part]
    say = [part, only, FEDORA, stages()[1][stage]]
    say += [run("git", "rev-parse", f"HEAD:{f}") for f in files]
    if stage in ("nvidia-kmod", "wl-kmod", "panel", "comp", "terminal"):  # Made for the kernel and the programs in the base image of today.
        say.append(run("skopeo", "inspect", "--format", "{{.Digest}}", f"docker://quay.io/fedora-ostree-desktops/cosmic-atomic:{FEDORA}"))
    else:  # Fedora and Flathub move on.
        say.append(time.strftime("%Y-%m"))
    return f"part-{part}-{hashlib.sha256(chr(10).join(say).encode()).hexdigest()[:20]}"


def build(part, target):
    stage, only, _, paths = PARTS[part]
    subprocess.run(["sudo", "podman", "build", "--layers=false", "--target", stage, "--build-arg", f"FEDORA_VERSION={FEDORA}",
                    "--build-arg", f"ONLY={only}", "-t", f"part-{part}", "-f", "ultima-image/Containerfile", "."], check=True)
    root = run("sudo", "podman", "image", "mount", f"part-{part}")
    subprocess.run(["sudo", "tar", "--zstd", "--xattrs", "--xattrs-include=user.*", "-cf", target, "-C", root, *paths], check=True)
    subprocess.run(["ls", "-lh", target], check=True)


def containerfile():
    head, found = stages()
    ready = {stage for stage, *_ in PARTS.values()}
    print(head + "".join(text for name, text in found.items() if name not in ready), end="")


command, *rest = sys.argv[1:]
if command == "list":
    print(json.dumps(list(PARTS)))
elif command == "key":
    print(key(*rest))
elif command == "build":
    build(*rest)
elif command == "stages":
    print(*sorted({stage for stage, *_ in PARTS.values()}))
elif command == "containerfile":
    containerfile()
else:
    sys.exit(__doc__)
