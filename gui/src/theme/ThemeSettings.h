#pragma once

namespace esotereel {
class ClientState;
}

namespace esotereel::theme {

// Reads the effective `core:ui.theme` setting ("Light" / "Dark" / "System",
// default "System"), loads the matching theme file from the std plugin
// directory, and applies it to the application. Never throws and never
// fails startup: when the setting cannot be read or no theme file is found,
// the built-in default (dark) theme is applied and a warning is logged.
void applyThemeFromSettings(ClientState *state);

} // namespace esotereel::theme
