#!/usr/bin/python3
"""Runs in the image build: apps have plain names ("Terminal", not "COSMIC Terminal").

The desktop's own apps carry their texts inside the program, as lines like `menu-about = About COSMIC
Terminal...`. Names lose the word; sentences about the desktop get "ProtOS", which happens to be just
as long. Lines keep their length, so nothing else in the program moves. Who made an app and its
licence stay as they are; the licence asks for that.
"""
import glob, os, re

LINE = re.compile(rb"(?m)^([a-z0-9][a-z0-9-]*) = ([^\n]*COSMIC[^\n]*)$")
NAMES = re.compile(rb"^(app|title|about|name|menu-about|open-with|cosmic-[a-z-]*|.*-title|.*-name)$")
# The first line of a text file has no line end before it in the program, only the end of the file before.
FIRST = re.compile(rb"(?m)(cosmic-[a-z-]+|app-name|xdg-name|xdg-entry) = ([^\n=]*COSMIC[^\n=]*)$")
KEEP = re.compile(rb"System76|licen[cs]e|copyright|github|credit|author|developer|translat", re.I)
# "COSMIC Terminal", "Terminal COSMIC", "COSMIC-Texteditor", "the COSMICu editor", "COSMICファイル"
WORD = re.compile("COSMIC(?=[\u0250-\uffff])|COSMIC\\w*[ \u00a0-]|[ \u00a0]COSMIC\\w*(?=\\W*$)|COSMIC(?=\\W)")


def plain(name):
    new = WORD.sub("", name)
    return new if new.strip(" .…„“\"'") else name


def fix(match):
    key, text = match.group(1), match.group(2)
    if KEEP.search(key) or KEEP.search(text):
        return match.group(0)
    if not NAMES.match(key):
        return key + b" = " + text.replace(b"COSMIC", b"ProtOS")
    new = plain(text.decode()).encode()
    # Spaces at the end of a line are ignored when it is read.
    return key + b" = " + new + b" " * (len(text) - len(new)) if len(new) <= len(text) else match.group(0)


def programs():
    changed = 0
    for path in sorted(glob.glob("/usr/bin/cosmic-*") + glob.glob("/usr/libexec/cosmic-*")):
        if os.path.islink(path) or not os.path.isfile(path):
            continue
        data = open(path, "rb").read()
        if not data.startswith(b"\x7fELF"):
            continue
        lines = []

        def note(m):
            new = fix(m)
            if new != m.group(0):
                lines.append(new.strip().decode())
            return new

        new = FIRST.sub(note, LINE.sub(note, data))
        assert len(new) == len(data), path
        if new != data:
            with open(path, "r+b") as f:
                f.write(new)
            changed += 1
            print(f"{path}: {len(lines)} texts, for example: {next((l for l in lines if l.isascii()), lines[0])}")
    assert changed > 3, "the texts are stored differently now"


def menu():
    for path in sorted(glob.glob("/usr/share/applications/*.desktop")):
        text = open(path, encoding="utf-8").read()
        if "COSMIC" not in text:
            continue
        out = []
        for line in text.split("\n"):
            key, _, value = line.partition("=")
            if re.match(r"(Generic)?Name(\[|$)", key):
                line = f"{key}={plain(value)}"
            elif re.match(r"Comment(\[|$)", key):
                line = f"{key}={value.replace('COSMIC', 'ProtOS')}"
            out.append(line)
        new = "\n".join(out)
        if new != text:
            open(path, "w", encoding="utf-8").write(new)
        names = re.findall(r"(?m)^Name=(.*)$", new)
        assert not any("COSMIC" in n for n in names), (path, names)
        print(f"{os.path.basename(path)}: {names[0] if names else ''}")


if __name__ == "__main__":
    programs()
    menu()
