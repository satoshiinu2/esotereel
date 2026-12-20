# Built-in themes (std plugin)

The built-in `dark.toml` / `light.toml` themes live here, in the std plugin,
next to the other data the std plugin owns (`shaders/`, `components/` …).
The std plugin holds only the color definitions (TOML, like everything else
in the plugin). Parsing the TOML and flattening the nested tables into
dotted token names is the Rust side's job (`gui-lib/src/theme.rs`, over
the gui-lib-c FFI — the GUI has no TOML parser); resolving and applying a theme —
`QPalette`, the generated stylesheet, and the custom paint colors — is the
Qt GUI's job (`gui/src/theme/Theme.*`). No Qt code lives in the plugin.

## Format

TOML, one `[colors]` table per file. Base tokens sit directly under
`[colors]`; semantic tokens nest in group tables, so no dotted key ever
needs quoting:

```toml
name = "Dark"
type = "dark"

[colors]
background = "#1e1e1e"
accent = "#007acc"

[colors.timeline]
clip = "auto"
playhead = "#ff5050"
```

The parser flattens nested tables into dotted token names
(`[colors.timeline]` + `clip` → `timeline.clip`). Because of that, a token
must not be both a leaf and a group: `timeline.clip` and
`timeline.clip.border` cannot coexist. Keep the camelCase suffix style
(`clipBorder`, `clipSelected`, …) for tokens in the same group.

- `type` is `"dark"` or `"light"`. It decides the direction of the `auto`
  derivations (see below).
- Each value is `"#rrggbb"` (also `"#rrggbbaa"` / `"#rgb"`), `"auto"`, or the
  key may be omitted (same as `"auto"`). A hex value pins that token: changing
  a base color does not move pinned tokens. An invalid value warns and falls
  back to `"auto"`; an unknown token is ignored with a warning.

## Tokens

Base tokens (dotless — the ones a theme author normally edits):

| Token | Used for |
| --- | --- |
| `background` | `QPalette::Window`, preview pasteboard |
| `surface` | `QPalette::Base` / `Button`, timeline row background |
| `foreground` | `QPalette::WindowText` / `Text` |
| `muted` | `QPalette::Mid`, inactive dock tab text |
| `accent` | `QPalette::Highlight` / `Link`, selection |
| `error` | playhead, drag-error colors |

Semantic tokens (grouped under `[colors.timeline]` — normally `"auto"`, derived in code from the base
tokens, so changing `accent` moves all of them at once):

| Token | `auto` derivation |
| --- | --- |
| `timeline.clip` | `accent`, lift 10 |
| `timeline.clipBorder` | `timeline.clip`, lift 12 |
| `timeline.clipSelected` | `timeline.clip`, lift 20 |
| `timeline.clipSelectedBorder` | `timeline.clipSelected`, lift 12 |
| `timeline.clipDragging` | `timeline.clip`, alpha 0.2 |
| `timeline.clipDraggingBorder` | `timeline.clipBorder`, alpha 0.2 |
| `timeline.clipGhost` | `timeline.clip`, alpha 0.7 |
| `timeline.selection` | `accent`, alpha 0.25 |
| `timeline.selectionBorder` | `accent`, lift 12 |
| `timeline.playhead` | `error` |
| `timeline.dragWrong` | `error`, alpha 0.7 |
| `timeline.dragWrongBorder` | `error`, lift 12 |

`lift n` moves lightness by n points: towards white in a dark theme,
towards black in a light theme. `alpha a` keeps the hue/lightness and sets
the alpha channel. The exact formulas live in `Theme::resolveAuto()`.

## How the GUI finds these files

The GUI reads the files directly from the filesystem at startup, without
waiting for plugin loading (plugin loading happens after the theme is
applied). Resolution order (first hit wins):

1. `ESOTEREEL_PLUGIN_DIR` (the same variable `main.cpp` passes to
   `ClientState`):
   - `<dir>/themes/dark.toml` (the variable points at the std plugin itself,
     as in `scripts/smoke-test.sh`), or
   - `<dir>/std/themes/dark.toml` (the variable points at the plugins root,
     as in `.vscode/launch.json` / `.zed/debug.json`), or
   - `<dir>/std_plugins/std/themes/dark.toml`.
2. Next to the executable (development builds and AppImage layouts):
   `<exe>/../../plugins/std`, `<exe>/../plugins/std`, `<exe>/plugins/std`,
   `<exe>/std_plugins/std`, `<exe>/../../std_plugins/std`.
3. Installed layout (`APPDIR` set, or the executable directory):
   `$APPDIR/usr/share/esotereel/std_plugins/std`, matching
   `Directories::install_dir()` / `std_plugins_dir()` in `lib/src/dirs.rs`
   (the installers copy `plugins/` to `std_plugins/`).

If no theme file is found, or a file is unparseable, the GUI warns and falls
back to a built-in default palette (dark) so startup never fails because of
a theme error.

## Plugin UI (future)

Plugin access to theme colors is deliberately out of scope for the first
version (decided 2026-12-12): no Rhai `ctx.theme` API. The TOML parsing
already lives on the Rust side (`gui-lib`), but resolved colors are still
GUI-only. When plugin UI (QML panels) lands, it should reuse the same
tokens through the GUI's single accessor, `Theme::color(token)`, rather
than inventing a second color system.
