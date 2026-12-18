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
| 0003 | `0003-git-neutralise-repository-config.patch` | `crates/git/src/command.rs` | **Local git commands cannot be made to run a program by the repository's configuration** (SPEC 7: opening or browsing a folder must never execute code from it). Upstream's `hardened_git` only disabled the credential prompt and detached stdin; `git status` in a folder whose `.git/config` sets `core.fsmonitor` ran that program. Every command built by `hardened_git` (all of `termide-git`'s local commands) now gets: `--no-pager -c core.fsmonitor=false -c core.hooksPath=/dev/null -c core.pager=cat -c log.showSignature=false -c diff.ignoreSubmodules=dirty`; an empty `-c key=` override for every `filter.*.clean/smudge/process`, `merge.*.driver` and `gpg[.*].program` set in the repository's own (local or worktree scope) configuration, found with `git config --show-scope --list` and kept per directory for 2 s; `--no-ext-diff --no-textconv` on `diff`, `show`, `log`, `diff-tree`, `diff-index`, `diff-files`, `stash show`, and `--no-textconv` on `blame`; and `GIT_EDITOR=true`, `GIT_SEQUENCE_EDITOR=true`. Four tests, one of which builds a repository hostile in each of these ways and checks that nothing runs while diffs still work. |
| 0004 | `0004-editor-set-syntax-from-path.patch` | `crates/panel-editor/src/core.rs` | **The editor's syntax can be chosen from a path by its host.** Adds `Editor::set_syntax_from_path`, a public wrapper over the crate-private highlight cache. `liska-tools edit` needs it for a file that does not exist yet (the buffer has no path until its first save) and after Save As under a name with another extension; upstream's shell reopens the file instead. No existing code is changed. |

## Behaviour changes that come with patch 0003

- Git hooks never run from the tools, including `pre-commit` and
  `commit-msg` on a commit made in the git pane (SPEC 6.2: "no
  repository-supplied program is run").
- A filter set in the repository's own config is skipped. A repository set up
  with `git lfs install --local` shows its LFS files as modified; the usual
  global `git lfs install` is in the user's config and keeps working.
- A submodule shows as changed only when its commit differs, not when its
  work tree is dirty: finding that out runs git inside the submodule under
  the submodule's own config.
- External diff tools and textconv are not used, the user's own included.
- Signing a commit with a `gpg.program` set in the repository's config fails;
  one set in the user's config works.

Not covered by patch 0003: `network_command` (fetch, pull, push: not part of
version 1) and the `git` calls outside `termide-git` (`panel-git-log`,
`agent-recall`, `app`), none of which Liska's tools use.
