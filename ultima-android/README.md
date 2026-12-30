# Android apps on ProtOS

`ultima-android` runs one Android app in one window, as an ordinary program: no virtual machine, no
emulated phone in the background. An app needs memory only while it is open.

## Where it comes from

This is a changed copy of **Tinydroid**, Copyright The Tinydroid Authors, from
<https://github.com/zhinea/tinydroid>, commit `2291216501ffd0887e215551f11e6dc3de2336e3` of 28 December
2026. That is the last one under the **Apache License 2.0** (see `LICENSE` and `NOTICE`). Later versions
have a licence that forbids commercial use. Nothing may be taken from them: no code, no texts, no fixes.
What is wrong here, we repair ourselves.

Android's own part (the folder `image`: framework, libraries, fonts, from Android 11) comes from the last
package of Tinydroid under the Apache License, v0.11.1. It is made from the source code that Google
publishes. `NOTICE` names every part of it with its licence, and `openjdk-classes-src.tar.gz` beside the
program is the source code of the classes that are under the GPL.

ProtOS is not a project of the Tinydroid authors, nor of Google. Android is a trademark of Google LLC.

## What we have changed

- `host/src/unix/window.rs` (new): a Wayland window of its own, that can be resized, with a bar for Back
  and full screen, keyboard, mouse, clipboard and sharp pictures on every screen. The original shows its
  Linux version in a web browser.
- `host/src/unix/sound.rs`, `tell.rs` (new): each app has its own volume; notifications and web pages go
  to the desktop.
- `host/src/unix/one.rs`: many apps at once, each in a folder of its own. The original allows one device
  per computer.
- `java/tinydroid/Box.java` (new): says what an APK is and wants, before it is installed.
- `core/src/fw`, `core/src/machine.rs`, `java/tinydroid/{Atm,Wm,Sys,Notes,Misc}.java`: the screen can
  change its size while an app runs; no status bar in a window.
- `java/com/android/internal/util/Predicate.java`: older apps with ACRA inside still ask for it.
- `core/src/a64/jni.rs`: native code that is marked `@CriticalNative` is called the way Android does it. StreetComplete needs that.
- `core/src/a64/hle.rs`: native code finds `JNI_GetCreatedJavaVMs` in the program, which the Rust parts of Matrix messengers look for.
- `core/src/natives/lang.rs`, `java/tinydroid/{Am,Pm}.java`: the boot class path, the details of the network
  and providers for every process are there. Vespucci, CrossWords and Amethyst did not start without them.
- Texts that people see say ProtOS.
- The version for Windows and for the browser, the tests and the web page are left out or not built.

## How it is built and used

`build.sh <folder>` builds it, also in the recipe of the system (`ultima-image/Containerfile`). It needs no
part of Google's SDK that would require accepting a contract.

People never start it directly. `ultima-androidbox` (in `ultima-security`) installs apps and starts each one
in a sandbox; `ultima-androidhandler-gui` (in `ultima-shell`) is the window for an `.apk` file.

## Limits

No Google Play and nothing that depends on it, no camera, microphone or Bluetooth, one finger only, only
apps with code for ARM64 or without native code. Apps with several processes, such as Firefox for Android,
do not run. The translation of ARM code is not a barrier against attacks; the sandbox around it is.
