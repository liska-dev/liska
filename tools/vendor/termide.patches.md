# Patches to vendored termide

Upstream: https://github.com/termide/termide at `d5f95e1` (v0.52.2).
The unmodified tree was committed first; every later change to
`tools/vendor/termide/` is listed here and saved as a patch file in
`tools/vendor/patches/termide/`. Patch paths are relative to the repository
root (apply with `git apply` from there).

When updating termide: replace the tree with the new upstream commit, commit
it unmodified, then re-apply the patches in order.

| # | Patch file | Files | What and why |
|---|---|---|---|
| 0001 | `0001-vfs-remote-backends-off-by-default.patch` | `crates/vfs/Cargo.toml`, `crates/vfs/src/lib.rs` | **Remote file backends off.** `termide-vfs`'s default features go from `sftp, ftp, smb, nfs, archive` to `archive` only, which cannot be done from outside the crate (SPEC 6.2). `VfsManager::connect_sftp`, `trust_host_key`, `connect_ftp`, `connect_smb` and `connect_nfs` get `#[cfg(not(feature))]` stand-ins that answer `VfsError::UnsupportedProtocol`, because `termide-panel-file-manager` calls them unconditionally and otherwise stops compiling. Removes russh, russh-sftp, suppaftp, smb2, nfs3_client and their trees: `cargo tree -p liska-tools -e normal,build` goes from 392 to 273 crates. |
| 0002 | `0002-highlight-load-languages-on-first-use.patch` | `crates/highlight/src/lib.rs` | **Syntax rules load one language at a time.** `TreeSitterHighlighter::new()` compiled the tree-sitter queries of all 23 languages (about 0.5 s) the first time anything was highlighted. It now only creates one empty `OnceLock` slot per name in `SUPPORTED_LANGUAGES`; `get_config` and `incremental_highlights` fill a language's slot on its first use, and embedded languages (CSS in HTML, a fence in Markdown) load the same way when a document has them. The public API is unchanged. The per-language grammar and query list keeps upstream's call sites, each with one extra `wanted` argument; only the wanted one is compiled. Two tests added. A language must be in `SUPPORTED_LANGUAGES` to be loadable, which upstream's `every_supported_language_has_a_config` and `detected_languages_are_all_loaded` tests already hold in step. |
