#!/usr/bin/python3
"""Changes COSMIC's window manager before it is built: comp-blur.py <source folder>.

On a PC without a working 3D driver (also "Start ProtOS (basic graphics)" and most virtual machines) previews of
windows are drawn by a second, slower drawing engine. Two things go wrong there with frosted glass, and each ends
the whole desktop:
- COSMIC does not prepare it in that engine (https://github.com/pop-os/cosmic-comp/issues/3196).
- A window that closes while the overview is open: the engine draws into a picture that is not there any more.
So it is prepared, and then left out: without a 3D driver it only costs time.
"""
import sys


def change(file, old, new, done=None):
    path = f"{sys.argv[1]}/src/backend/{file}"
    code = open(path, encoding="utf-8").read()
    if done and done(code):
        return
    assert code.count(old) == 1, f"the window manager has changed, look at {file} again"
    open(path, "w", encoding="utf-8", newline="\n").write(code.replace(old, new))


change("kms/mod.rs", "    unsafe { Ok(GlowRenderer::new(context)?) }\n", """    let mut renderer = unsafe { GlowRenderer::new(context)? };
    super::render::init_shaders(std::borrow::BorrowMut::borrow_mut(&mut renderer))
        .context("Failed to compile shaders")?;
    Ok(renderer)
""", lambda code: "init_shaders(" in code.split("fn software_renderer", 1)[1].split("\n}\n", 1)[0])  # in COSMIC since December 2026
change("render/wayland/blur_effect.rs", "        if strength == 0 || geometry.size.w == 0. || geometry.size.h == 0. {\n",
       """        if strength == 0
            || geometry.size.w == 0.
            || geometry.size.h == 0.
            || Borrow::<GlesRenderer>::borrow(renderer.glow_renderer()).is_software()
        {
""")
