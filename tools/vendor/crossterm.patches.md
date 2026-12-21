# Patches to vendored crossterm

Upstream: crossterm 0.29.0 as published on crates.io (`36d95b2`). The
unmodified package was committed first; every later change to
`tools/vendor/crossterm/` is listed here and saved as a patch file in
`tools/vendor/patches/crossterm/`. Patch paths are relative to the repository
root (apply with `git apply` from there).

When updating crossterm: if the new version has an equivalent fix, depend on
it from crates.io again and remove the copy. Otherwise replace the tree with
the new package, commit it unmodified, then re-apply the patches in order.

| # | Patch file | Files | What and why |
|---|---|---|---|
| 0001 | `0001-unix-read-input-ready-with-a-resize.patch` | `src/event/source/unix/mio.rs` | **Input that is ready together with a resize is read at once.** The Unix reader waits on the terminal and on the window-size signal with mio, whose readiness is edge-triggered: a source is reported once, and again only when something new arrives on it. When both were ready in one wait, the signal came first and `try_read` returned the resize straight away, so the terminal's readiness was used up and its input stayed unread until the next keypress. Liska resizes a pane and tells its program where the focus is in one step; a tool that then got no other input kept looking focused, and the browser test `test_every_theme_shows_everywhere_at_once` failed on about one run in two. The reader now notes the resize, reads the terminal, and hands out the resize after the input. Nothing else changes: the same events, the resize at most one call later. `liska-tools/tests/input_with_resize.rs` raises the signal, then writes input, and only then reads; with the published reader the input is lost. |
