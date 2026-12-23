#!/usr/bin/python3
"""Runs in the live image build: makes the installer show how much has been copied.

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
            while not done.wait(4):
                part = min(int((used() - before) / expected * 100), 99)
                minutes = int((time.monotonic() - start) / 60)
                text = "Copying ProtOS to the disk: {} %".format(max(part, 0))
                if minutes:
                    text += ", {} min so far".format(minutes)
                if part >= 99:
                    text = "Copying is almost done, finishing the last files ({} min so far)".format(minutes)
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
