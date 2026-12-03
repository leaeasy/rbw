# Local GPUI patch

Based on gpui 0.2.2 from crates.io. The sources, build resources, manifest,
README and license are retained; registry metadata, lockfile, examples and
integration tests are omitted.

The Wayland and X11 clients no longer stop the platform event loop when their
last native window is destroyed. The application controls exit through its
`on_window_closed` callback and `App::quit`. This lets rbw-gui destroy its window
and remove its taskbar entry while its StatusNotifierItem and application task
continue running. Reopening creates a new native window. Without a tray, the
application's last-window callback still quits normally.
The compact query window additionally exposes Window::set_input_bounds through
PlatformWindow, with a Wayland wl_surface input-region implementation. This
lets the unused part of a fixed transparent surface pass pointer input through
without changing the native geometry as search results expand and collapse.
