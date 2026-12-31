# Contributing to Esotereel

Thanks for your interest in Esotereel. This document covers the development
environment, the workflow, and the rules pull requests are expected to
follow. The rules are strict on purpose: they keep the Rust/C++ boundary
and the dependency set under control.

## Development environment

Supported platforms (all built in CI, on x86_64 and ARM64 where
applicable): Windows, macOS, and Linux.

You need:

- **CMake 3.16 or later** and **Ninja**. The GUI is C++23.
- **Rust, stable toolchain.** There is no pinned Rust version; CI tracks
  stable. The workspace uses Rust edition 2024, so Rust 1.85 or newer is
  required. You also need `cbindgen` (`cargo install cbindgen --locked`),
  which generates the FFI header for the GUI.
- **Qt 6.12.0** (the version CI builds against) with these modules:
  **Core, Gui, Widgets, Network, LinguistTools**. The Qt Advanced Docking
  System is fetched automatically by CMake. If CMake cannot find Qt, set
  the `Qt6_DIR` or `QT_DIR` environment variable to your Qt installation.
- **FFmpeg development libraries**: libavcodec, libavformat, libavutil,
  libswscale, and libavdevice.
  - Linux: `libavcodec-dev libavformat-dev libavutil-dev libswscale-dev
    libavdevice-dev` (plus the X11/Wayland development packages listed in
    `.github/workflows/ci.yml`)
  - macOS: `brew install ffmpeg pkg-config`
  - Windows: use a BtbN FFmpeg-Builds 9.1 shared build and set
    `FFMPEG_DIR` to its location

Build:

```bash
cmake -G Ninja -S . -B build -DCMAKE_BUILD_TYPE=Release && cmake --build build
```

### Command-line options

The binaries take no environment variables. The standalone core server
accepts:

| Option | Meaning |
| --- | --- |
| `--addr <addr>` | Listen address (default `127.0.0.1:12345`). Non-loopback binds are refused unless `--allow-remote-bind` is given. |
| `--allow-remote-bind` | Explicitly allow a non-loopback listen address. There is no TLS yet; only enable this on a trusted LAN. |
| `--default-level <level>` | Level remote participants join with: `visitor` (default), `member`, or `operator`. `member` assumes a trusted LAN with no authentication. Even `operator` cannot discard the current project (new / open / autosave restore are ADMIN-only). |
| `--upload-quota-bytes <n>` | Per-connection cumulative upload quota in bytes (default 4 GiB). |
| `--local-token <token>` | Token a client presents in `Hello` to prove it is the local (host) connection. Without it, no local connection exists. |
| `--plugin-dir <path>` | Path of the standard plugin directory. |
| `--working-dir <path>` | Working directory for the server. |

The GUI accepts `--connect <addr>` (join a server as a remote participant,
skipping the startup dialog), `--local` (start locally with a new project,
skipping the dialog), and `--plugin-dir` / `--working-dir` as above. Its
internal server always binds an ephemeral loopback port (`127.0.0.1:0`)
with default session settings; exposing a server to the LAN is done with
the standalone core server and its options.

## Workflow

- Branch from `master`, one topic per branch. Do not push directly to
  `master`; open a pull request instead.
- Keep each change focused. Unrelated fixes belong in separate pull
  requests.
- Make sure the build and the existing tests pass before opening a pull
  request:

  ```bash
  cargo test --workspace
  ```

### Pull request descriptions

Every pull request description must state:

- **What** changed and **why**.
- **How it was verified**: which builds and tests you ran, and their
  results.

If something was not verified — a platform you could not test, a test you
did not run — say so explicitly. Do not present an unverified change as
verified.

## Commit messages

Commit messages follow [Conventional Commits](https://www.conventionalcommits.org/):

```
type(scope): description
```

- `type` is one of:
  - `feat` — a new feature
  - `fix` — a bug fix
  - `refactor` — a change that neither fixes a bug nor adds a feature
  - `perf` — a performance improvement
  - `docs` — documentation only
  - `build` — build system, dependencies, editor/tooling configuration
  - `ci` — CI configuration
  - `chore` — anything else that does not modify source or tests
- `scope` names the area you touched, for example `core`, `lib`, `gui`,
  `gui-lib`, `gui-lib-c`, `plugin`, `network`, `project`, or `render`. It may be omitted
  when a change spans areas.
- `description` is a short, lowercase summary of the change. Reference
  issues and pull requests with `#123` where relevant.

Examples from the history:

```
feat(core): make server address configurable via --addr
fix: rotate the GUI internal server port
build: add Zed build and debug configurations
docs: remove ISSUES.md and REFACTORING_AUDIT.md
```

One commit per feature or fix. Do not mix unrelated changes in a single
commit.

## Dependency policy

Do not add new dependencies — Rust crates, Qt modules, or system
libraries — unless the pull request justifies why the existing
dependencies and the standard library are not enough. Every dependency
is a long-term maintenance and build cost on three platforms.

## API compatibility

The Rust/C++ FFI surface (the cbindgen-generated header and the types
that cross it) and the client–server network protocol are public
interfaces. Do not change them without a clear reason. When a change is
necessary, update the callers on both sides in the same pull request and
call the interface change out in the description.

## Error handling

- Fail visibly: return an error, log it, or reject the operation. Do not
  silently fall back to a default and continue as if nothing happened.
- Never let a panic cross the FFI boundary. Production Rust code avoids
  `panic!`, `unwrap()`, and `expect()` outside genuinely unrecoverable
  states; propagate errors with `Result` instead.
- Error types split by layer boundary. `EsotereelError` exists to avoid
  anyhow's ambiguity: returns that cross a layer boundary (lib → gui-lib,
  gui-lib → FFI, server → client) use `Result<T, EsotereelError>` so the
  detail travels as a type, not a string. `anyhow` stays for flexibility
  inside a layer, where the failure ends in display or logging. Convert
  anyhow → `EsotereelError` at the boundary only
  (`EsotereelError::from_anyhow`); never convert back.

## Code style

- C++ code is formatted with `.clang-format` in the repository root.
- Match the style of the surrounding code.
- Comments are short fragments, not sentences (e.g. `// 再衝突チェック`,
  `// 挟まれ → キャンセル確定`). Write them in Japanese; keep type names
  as they are.
  - "What" only at code boundaries, briefly. "Why" only the reason,
    briefly.
  - Public API (`pub` types and functions) gets a doc comment: short,
    only the guarantee and the failure case. Use a list only when there
    are many conditions.
  - A TODO must carry a reason or an issue number. Bare TODOs are not
    allowed.
  - If a comment disagrees with the code, fix the code or delete the
    comment. Do not leave it.
- Design decisions go in `docs/` (what was decided, what was rejected,
  and why). Plugin-author documentation is updated together with the
  implementation. The README covers only what the software can do, not
  internal design.
- C++: always use braces for `if` / `else` / `for` / `while`, even for a
  single statement (including a bare `return`). Do not write
  `if (cond)` followed by a lone `return;` — write it with braces,
  with the body on its own line.
- Rust: do not parenthesize `if` conditions (`if cond { }`, not
  `if (cond) { }` — the latter triggers the `unused_parens` warning).
  Braces are required by the language.
- Rust: resolve types with `use` imports at the top of the file; avoid
  fully qualified paths inline. The exception is name collisions:
  qualify `rkyv::Serialize` vs `serde::Serialize` (and similar) instead
  of aliasing.
- Prefer methods over free functions for operations centred on a type:
  do not write `fn get_project_clips(project: &Project)`; write a
  method on `Project` and call `project.clips()` instead. Free functions
  are for type-agnostic work: operations spanning several types, generic
  utilities, and entry points.
- The full rulebook for AI agents, including these rules, is in
  [AGENTS.md](AGENTS.md).

### Naming case: kebab on the surface, snake inside

Names are split by layer, not unified into one case everywhere:

- **Surface names use kebab-case**: names people write and read as
  vocabulary — tags in expressions (`#has-video-stream`) and
  documentation file names (`data-flow.md`).
- **Internal and configuration names use snake_case**: TOML keys
  (`[[kinds.asset_candidate]]`), setting keys
  (`core:clip.canvas_width`), and enum values in config/manifest files
  (`timeline_toolbar`, `user_only`, `run_script`). Manifest enum values
  such as action placements (`timeline_toolbar`, `assets_nav`) and
  action types (`run_script`, `open_panel`) belong to this
  configuration/declaration layer, not the surface layer, even though
  plugin authors write them; they also appear inside setting keys
  (`core:actions.layout.timeline_toolbar`), so kebab-casing them would
  mix cases within one name.
- **`NamespacedID` follows Rust crate naming**: the `plugin_id` part is
  a package name, so kebab-case (`std`, `action-test`); the `local_id`
  part is a module path, so snake_case with `.`/`:` hierarchy
  (`std:clip_split`, `core:clip.canvas_width`, `std:video:media`).
  Uppercase is not allowed in either part. This is enforced by
  `NamespacedID` validation, not just convention.

The reason is that the two layers are read differently: surface names
appear inside expressions and prose, where hyphens read as part of the
word, while config keys follow TOML and Rust field conventions, where
underscores are the norm. When adding a name, decide which layer it
belongs to first; do not mix cases within one layer. In code this means
`#[strum(serialize_all = "kebab_case")]` for surface vocabularies and
`#[serde(rename_all = "snake_case")]` for config/manifest enums.

## Issues

Report bugs as GitHub Issues. Include reproduction steps and what you
expected to happen; a minimal project or log output helps a lot.

## AI-assisted contributions

Contributions written with the help of AI agents are welcome — the
maintainer uses them too. Agents working on this repository must follow
these rules (also stated in [AGENTS.md](AGENTS.md), which is the full
rulebook):

- Do not introduce new dependencies without justification.
- Do not make unrelated changes.
- Do not modify public interfaces without a clear reason.
- Do not commit or push changes unless explicitly requested.

You are responsible for the code you submit, whether or not an agent
wrote it: make sure you understand it and that it builds and passes
tests.

## License

Esotereel is licensed under the GNU General Public License v3.0,
except for the contents of `plugins/`, which are licensed under the
BSD 3-Clause License (see `plugins/LICENSE`).
By submitting a contribution, you agree that it is included under the
same license.
