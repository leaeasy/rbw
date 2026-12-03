This directory contains gpui-component 0.5.1 from crates.io, under its original
Apache-2.0 license (LICENSE-APACHE). Cargo uses this local copy through the
workspace's [patch.crates-io] table.

Local changes:

- src/window_border.rs: use an 8px radius for the top corners of client-decorated
  windows. The existing tiling checks keep corners square against screen edges.
- src/root.rs: apply the same corner radii to the root background and constrain
  content overflow to the root bounds. The application's own background, title
  bar and close-button hover also use matching radii (GPUI's overflow mask is
  rectangular, not a rounded descendant clip).
- Root::compact_frame/set_compact_height: optional fully rounded utility panel
  inside a fixed transparent surface. Panel height changes do not resize the
  native surface, so a Wayland compositor cannot re-center it during searches.
  The compact frame disables interactive resize handles and limits Wayland
  pointer input to the visible panel through GPUI's set_input_bounds extension.

The registry metadata, upstream lockfile and tests are omitted. Other source and
locale files are unchanged. Reapply these changes when updating the library.
