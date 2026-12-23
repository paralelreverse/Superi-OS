#!/usr/bin/python3
"""Changes COSMIC's window manager before it is built: comp-blur.py <source folder>.

On a PC without a working 3D driver (also "Start ProtOS (basic graphics)") previews of windows are drawn by a
second, slower drawing engine. COSMIC does not prepare the frosted glass in it, so the whole desktop ends as soon
as the overview shows a window with frosted glass. https://github.com/pop-os/cosmic-comp/issues/3196
"""
import sys

path = f"{sys.argv[1]}/src/backend/kms/mod.rs"
code = open(path, encoding="utf-8").read()
old = "    unsafe { Ok(GlowRenderer::new(context)?) }\n"
assert code.count(old) == 1, "the window manager has changed, look at software_renderer again"
code = code.replace(old, """    let mut renderer = unsafe { GlowRenderer::new(context)? };
    super::render::init_shaders(std::borrow::BorrowMut::borrow_mut(&mut renderer))
        .context("Failed to compile shaders")?;
    Ok(renderer)
""")
open(path, "w", encoding="utf-8").write(code)
