#!/usr/bin/python3
"""Changes COSMIC's window manager before it is built: comp-blur.py <source folder>.

On a PC without a working 3D driver (also "Start ProtOS (basic graphics)" and most virtual machines) the processor
draws everything, through Mesa's llvmpipe. Two things go wrong there, and each ends the whole desktop:
- COSMIC does not prepare frosted glass in the engine that draws previews of windows
  (https://github.com/pop-os/cosmic-comp/issues/3196).
- Each screen has a thread of its own, and previews are drawn in another. When one of them asks Mesa for a signal
  that its drawing is done, llvmpipe (lp_fence_get_fd) first finishes the drawings of all threads, also those that
  are being drawn at that moment, and those then draw into nothing. So no such signals are made without a 3D driver:
  whoever draws waits until it is done, as llvmpipe does anyway before it hands out the signal.

COSMIC also has no mouse for programs that show this PC to somebody else. "Let somebody help you" in Settings
(wayvnc) needs one, and smithay has it ready to use.
"""
import sys


def change(file, *changes, done=None):
    path = f"{sys.argv[1]}/src/{file}"
    code = open(path, encoding="utf-8").read()
    if done and done(code):
        return
    for old, new in changes:
        assert code.count(old) == 1, f"the window manager has changed, look at {file} again"
        code = code.replace(old, new)
    open(path, "w", encoding="utf-8", newline="\n").write(code)


change("backend/kms/mod.rs", ("    unsafe { Ok(GlowRenderer::new(context)?) }\n", """    let mut renderer = unsafe { GlowRenderer::new(context)? };
    super::render::init_shaders(std::borrow::BorrowMut::borrow_mut(&mut renderer))
        .context("Failed to compile shaders")?;
    Ok(renderer)
"""),
       done=lambda code: "init_shaders(" in code.split("fn software_renderer", 1)[1].split("\n}\n", 1)[0])  # in COSMIC since December 2026
for file in "mod.rs", "device.rs", "surface/mod.rs":
    change(f"backend/kms/{file}", ("GlowRenderer::new(", "crate::backend::kms::render::gles::glow_renderer("))
change("backend/kms/render/gles.rs", ("/// Errors raised by the [`GbmGlesBackend`]\n", """/// Like `GlowRenderer::new`, but without signals for other threads and programs if the processor draws.
///
/// # Safety
///
/// See [`GlowRenderer::new`]
pub unsafe fn glow_renderer(
    context: smithay::backend::egl::EGLContext,
) -> Result<GlowRenderer, GlesError> {
    use smithay::backend::{egl::EGLDevice, renderer::gles::Capability};

    let mut capabilities = unsafe { GlowRenderer::supported_capabilities(&context)? };
    if EGLDevice::device_for_display(context.display()).map_or(true, |device| device.is_software()) {
        capabilities.retain(|capability| *capability != Capability::ExportFence);
    }
    unsafe { GlowRenderer::with_capabilities(context, capabilities) }
}

/// Errors raised by the [`GbmGlesBackend`]
"""))

mouse = lambda code: "VirtualPointerManagerState" in code  # when COSMIC has it itself
change("state.rs", ("        VirtualKeyboardManagerState::new::<State, _>(dh, client_not_sandboxed);\n", """        VirtualKeyboardManagerState::new::<State, _>(dh, client_not_sandboxed);
        smithay::wayland::virtual_pointer::VirtualPointerManagerState::new::<State, _>(
            dh,
            client_not_sandboxed,
        );
"""), done=mouse)
change("wayland/handlers/virtual_keyboard.rs", ("impl VirtualKeyboardHandler for State {\n", """impl smithay::wayland::virtual_pointer::VirtualPointerHandler for State {
    fn process_virtual_pointer_event(
        &mut self,
        event: InputEvent<smithay::wayland::virtual_pointer::VirtualPointerBackend>,
    ) {
        self.process_input_event(event, InputBackendId::VirtualKeyboard);
    }
}

impl VirtualKeyboardHandler for State {
"""), done=lambda code: "impl smithay::wayland::virtual_pointer" in code)

# Windows programs show lists of suggestions in small windows without a title, and Windows leaves the keyboard where it
# was. COSMIC gave it to the list, and the letters typed at that moment were lost.
change("shell/mod.rs", ("        let maybe_focused = workspace.focus_stack.get(&seat).iter().next().cloned();\n        if let Some(FocusTarget::Window(focused)) = maybe_focused\n", """        let maybe_focused = workspace.focus_stack.get(&seat).iter().next().cloned();
        let leaves_keyboard = window.title().is_empty()
            && window.app_id().to_lowercase().ends_with(".exe")
            && matches!(&maybe_focused, Some(FocusTarget::Window(focused)) if focused.active_window().app_id() == window.app_id());
        if let Some(FocusTarget::Window(focused)) = maybe_focused
"""), ("        let new_target = if should_be_minimized {\n", "        let new_target = if should_be_minimized || leaves_keyboard {\n"))
