# HyprNote Workspace Guidelines

## Build & Resource Sync
- Any new `.rs` module under `crates/rnote-ui/src/` must be added to `rnote_ui_sources` in `crates/rnote-ui/src/meson.build`.
- Any new `.ui`, `.svg`, or asset under `crates/rnote-ui/data/` must be registered in both `crates/rnote-ui/data/resources.gresource.xml` and `crates/rnote-ui/data/meson.build`.
- Run tests inside `hyprnote-dev:f45` using the `hyprnote-build-test` skill; never run `cargo test --workspace` directly because `rnote-cli` hits an `atexit` SIGSEGV when unified with `rnote-engine`/`rnote-ui`.

## GTK4 & Async Safety (`rnote-ui`)
- Guard `refresh_ui` / `update_ui` / `refresh_format_ui` methods with a `Cell<bool>` re-entrancy guard before mutating widgets programmatically so `changed` / `toggled` signals do not cascade.
- Downgrade `self`, `appwindow`, and scroll adjustments to weak references (`downgrade()`) inside `glib::spawn_future_local`, timeout closures, and adjustment handlers, and disconnect stored signal handlers in `dispose()` / `disconnect_connections()`.
- Never call `futures::executor::block_on()`, `std::thread::sleep()`, or synchronous subprocesses (e.g. `html_render`, `curl`) on the GTK main thread; `.await` futures inside `spawn_local`, run blocking work via `blocking::unblock()` *before* locking `canvas.engine_mut()`, and pass API keys via `0600` config files instead of CLI args.
- Reuse a single `CssProvider` per widget (call `load_from_string()` on update instead of adding new providers), and remove stored `glib::SourceId` timers in `dispose()`.

## Engine, Geometry & Text Invariants (`rnote-engine`)
- Guard `NaN`/non-finite/`<= 0.0` dimensions before `.clamp()` or division, use `Aabb::new_positive()` for external coordinates (e.g. `.xopp`), and convert `Rgba8` to `Rgb8` before `JpegEncoder`.
- Call `remove_attrs_for_range()` and clamp shifted ranges to `from_pos` when deleting text in `TextStroke` so `ranged_text_attributes` stay on valid UTF-8 char boundaries.
- Update `key_tree` and mark `rendering_dirty` whenever mutating stroke positions directly in `StrokeStore`.

## Engine, MCP & Built-in AI Parity
- Register new document/stroke tools in `rnote_engine::mcp` (`McpMutation`, `openai_tools_schema()`, `execute_engine_tool()`) so both `rnote-cli` MCP and the built-in OpenRouter `RnAiChatPanel` share one unified tool implementation.
- Preserve existing `rnote-engine` `WidgetFlags` emission and `canvas.queue_draw()` after mutating `canvas.engine_mut()`.
