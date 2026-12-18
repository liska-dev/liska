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
| 0004 | `0004-panel-git-status-selection-and-start-view.patch` | `crates/panel-git-status/src/lib.rs`, `crates/panel-git-status/src/props.rs` | **The git status panel tells its host what is selected and can be started on a worktree or submodule.** Three additions, no change to what the panel does by itself. `selected_file()` becomes public: the panel asks for a file to be opened with `PanelEvent::OpenFile(path)` alone, and Liska opens a diff that must know whether the row is staged. `show_branch(name)` shows the working copy a branch is checked out in, as picking it in the branch list does, and `show_repo(path)` selects a repository of the list, as picking it in the repository list does: the panel always opens on the outermost main working copy, and `liska git` started inside a linked worktree or a submodule must show that one (SPEC 6.2: "the repository containing the starting folder"). |
| 0005 | `0005-git-neutralise-ssh-key-command-and-config-hooks.patch` | `crates/git/src/command.rs` | **Two more programs a repository's configuration can name** (extends 0003). `gpg.ssh.defaultKeyCommand` is run by `git commit` when the repository sets `commit.gpgSign=true` and `gpg.format=ssh` without a signing key: found by Liska's hostile-repository test (`liska-tools/tests/hostile_repo.rs`), where a commit made from the git pane ran it. It is now one of the keys given an empty `-c key=` override when set in the repository's own configuration. Hooks defined in the configuration (`hook.<name>.command`, in recent git) do not live under `core.hooksPath`; each one set in the repository's own configuration gets the empty override and `-c hook.<name>.enabled=false`. The first is covered by the test; the second is not verified: the git on the build machine (2.34) has no such hooks. |
| 0006 | `0006-editor-set-syntax-from-path.patch` | `crates/panel-editor/src/core.rs` | **The editor's syntax can be chosen from a path by its host.** Adds `Editor::set_syntax_from_path`, a public wrapper over the crate-private highlight cache. `liska-tools edit` needs it for a file that does not exist yet (the buffer has no path until its first save) and after Save As under a name with another extension; upstream's shell reopens the file instead. No existing code is changed. |
| 0007 | `0007-git-read-config-outside-the-cache-lock.patch` | `crates/git/src/command.rs` | **Reading a repository's configuration no longer holds up git commands for other folders** (refines 0003). `repo_program_keys` kept its process-wide cache locked while it ran `git config --list`, so every hardened git command on every thread waited for whichever one was reading. One tool process hardly notices; Liska's test binary, with the git pane's, the file manager's and the editor's tests running git on some sixty threads at once, had background status and diff results arrive after the tests' five-second waits. The cache is now locked only to look up and to store; two threads may read the same folder at once and get the same answer. What is overridden is unchanged. |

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
  one set in the user's config works. The same goes for an ssh signing key
  found by a `gpg.ssh.defaultKeyCommand` set in the repository's config
  (patch 0005).

Not covered by patch 0003: `network_command` (fetch, pull, push: not part of
version 1) and the `git` calls outside `termide-git` (`panel-git-log`,
`agent-recall`, `app`), none of which Liska's tools use.
