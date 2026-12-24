#!/usr/bin/python3
"""Changes COSMIC's Terminal before it is built: term-close.py <source folder>.

After its window is gone, a second thread still talks to the desktop while the first one takes the connection apart,
and one time in five it crashes. ProtOS's own apps end the moment their window is closed; so does this one now.
The shells in it end with it, as they do anyway.
"""
import sys

path = sys.argv[1] + "/src/main.rs"
code = open(path, encoding="utf-8").read()
assert "fn on_close_requested" not in code, "the Terminal has changed, look at it again"
for old, times, new in [
    ("return window::close(window_id);", 2, "end_now(window_id);"),
    ("impl Application for App {\n", 1, """/// Nothing is left to do once the window is gone, and what the libraries do then can crash.
fn end_now(_window: window::Id) -> ! {
    unsafe extern "C" {
        fn _exit(code: i32) -> !;
    }
    unsafe { _exit(0) }
}

impl Application for App {
    fn on_close_requested(&self, id: window::Id) -> Option<Message> {
        if self.core.main_window_id() == Some(id) {
            end_now(id);
        }
        None
    }

"""),
]:
    assert code.count(old) == times, "the Terminal has changed, look at it again"
    code = code.replace(old, new)
open(path, "w", encoding="utf-8", newline="\n").write(code)
