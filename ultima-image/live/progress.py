#!/usr/bin/python3
"""Runs in the live image build: makes the installer show how much has been copied, and ask for enough space.

Copying is only the first half: then the installer puts the files in their places, which takes about
as long and does not make the disk fuller, so that half is counted by time.

bootc prints "layers needed: 266 (9.4 GB)" and then nothing until it is done, which on an old PC is most
of an hour. The installer now looks at the disk every few seconds and says how full it is.
"""
import importlib.util, py_compile

path = importlib.util.find_spec("pyanaconda.modules.payloads.payload.rpm_ostree.installation").origin
code = open(path, encoding="utf-8").read()

WATCH = '''
    def _watch_copying(self):
        """ProtOS: report how much of the system is on the disk already."""
        import threading
        import time

        def read(name):
            with open("/usr/share/ultima/" + name) as f:
                return int(f.read())

        def used():
            s = os.statvfs(self._physroot)
            return (s.f_blocks - s.f_bfree) * s.f_frsize

        done = threading.Event()
        try:
            # The disk is compressed; the AI models cannot be made smaller.
            models = read("size-ai")
            expected = (read("size-all") - models) * 0.52 + models
            before = used()
        except (OSError, ValueError):
            return done
        start = time.monotonic()

        def watch():
            most, grew, copied_at, shown = 0, start, None, 0
            while not done.wait(4):
                now = time.monotonic()
                size = used() - before
                if size > most + expected * 0.003:
                    most, grew = size, now
                # Copied: nearly everything is there, or it has stopped growing after most of it.
                if copied_at is None and (size >= expected * 0.99 or (size > expected * 0.6 and now - grew > 60)):
                    copied_at = now
                if copied_at is None:
                    part = size / expected * 54
                else:
                    part = 54 + min((now - copied_at) / (copied_at - start), 1) * 45
                shown = max(shown, int(part))
                minutes = int((now - start) / 60)
                with open("/tmp/copying.log", "a") as f:
                    f.write("{} s, {} of {} MB, {} %\\n".format(int(now - start), size >> 20, int(expected) >> 20, shown))
                text = "{}: {} %".format("Copying ProtOS to the disk" if copied_at is None else "Setting up ProtOS on the disk", shown)
                if minutes:
                    text += ", {} min so far".format(minutes)
                self.report_progress(text + ". On an old PC this can take an hour.")

        threading.Thread(target=watch, daemon=True).start()
        return done
'''


def once(old, new):
    global code
    assert code.count(old) == 1, f"the installer has changed: {old!r} is there {code.count(old)} times"
    code = code.replace(old, new)


once("    def _parse_bootc_output(self, line):\n", WATCH.lstrip("\n") + "\n    def _parse_bootc_output(self, line):\n")
once('        self.report_progress(_("Deploying image: {}").format(line', '        log.debug(_("Deploying image: {}").format(line')
once("            for line in execReadlines(bootc_cmd, bootc_args):\n", "            copied = self._watch_copying()\n            for line in execReadlines(bootc_cmd, bootc_args):\n")
once('        log.info("Bootc deploy complete")\n', '        copied.set()\n        log.info("Bootc deploy complete")\n')
once('            raise PayloadInstallationError(error_message) from e\n\n        copied.set()', '            copied.set()\n            raise PayloadInstallationError(error_message) from e\n\n        copied.set()')
open(path, "w", encoding="utf-8").write(code)
py_compile.compile(path, doraise=True)
print("the installer shows its progress")

# It takes every system of this kind for 500 MB. Whoever makes room next to Windows would be told that 626 MB are
# enough, and be left with half a system. ProtOS takes 13 GB, and an update needs room for the next one beside it.
path = importlib.util.find_spec("pyanaconda.modules.payloads.source.bootc.bootc").origin
code = open(path, encoding="utf-8").read()
once('return Size("500 MB").get_bytes()', 'return Size("22 GB").get_bytes()')
open(path, "w", encoding="utf-8").write(code)
py_compile.compile(path, doraise=True)
print("the installer asks for enough space")
