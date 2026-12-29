# For the desktop itself, which starts from a login shell: see /usr/libexec/ultima/ultima-graphics-env.
if [ -z "${VK_LOADER_DRIVERS_DISABLE:-}" ] && [ -x /usr/libexec/ultima/ultima-graphics-env ]; then
    VK_LOADER_DRIVERS_DISABLE=$(/usr/libexec/ultima/ultima-graphics-env)
    if [ -n "$VK_LOADER_DRIVERS_DISABLE" ]; then export VK_LOADER_DRIVERS_DISABLE="${VK_LOADER_DRIVERS_DISABLE#*=}"; else unset VK_LOADER_DRIVERS_DISABLE; fi
fi
