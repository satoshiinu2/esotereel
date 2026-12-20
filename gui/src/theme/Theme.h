#pragma once

#include <QColor>
#include <QMap>
#include <QPalette>
#include <QString>

namespace esotereel::theme {

// The `core:ui.theme` setting key (declared in lib/src/plugin/settings/registry.rs).
inline constexpr const char *kSettingKey = "core:ui.theme";

// One theme: a `[colors]` table loaded from a TOML file
// (plugins/std/themes/dark.toml / light.toml). Base tokens sit directly
// under `[colors]`; semantic tokens nest in group tables
// (`[colors.timeline]`), flattened to dotted names (`timeline.clip`) by
// the Rust parser in gui-lib. Values are hex colors, "auto", or omitted
// (= "auto"). `auto` values are derived in code from the base tokens, so
// changing `accent` moves every derived token at once; a hex value pins
// its token. QSS is never the source of truth: the resolved colors feed
// QPalette, the generated stylesheet, and custom painting alike.
//
// Only parsing is delegated to Rust (the GUI has no TOML parser); the
// resolver itself stays here so it can be unit-tested on its own.
// Settings glue lives in ThemeSettings.{h,cpp}. Plugin access to theme
// colors is out of scope for the first version (see
// plugins/std/themes/README.md); when plugin UI lands, it should read
// tokens through Theme::color().
class Theme {
  public:
    // Built-in fallbacks used when no theme file can be loaded, so startup
    // never fails because of a theme error.
    static Theme defaultDark();
    static Theme defaultLight();

    // Loads a theme from a TOML file. Returns false and leaves this theme
    // unchanged when the file cannot be read or parsed.
    bool loadFromFile(const QString &path);
    // Same, from TOML text (used by the unit test).
    bool loadFromToml(const QByteArray &toml);

    QString name() const {
        return m_name;
    }
    bool isDark() const {
        return m_dark;
    }

    // Resolved color for a token. Never returns an invalid color: unknown
    // tokens fall back to `foreground`, missing base tokens to the built-in
    // defaults.
    QColor color(const QString &token) const;

    // QPalette built from the base tokens.
    QPalette palette() const;
    // Stylesheet generated from the resolved tokens (placeholders in the
    // template are replaced with resolved colors).
    QString styleSheet() const;

    // Applies this theme to the application: Fusion style (so QPalette is
    // honored on every platform), palette, generated stylesheet, and a
    // re-polish of all widgets.
    void applyToApplication() const;

    // Resolves a theme choice ("Light" / "Dark" / "System", case
    // insensitive) to dark-or-light. "System" follows the OS color scheme
    // via QStyleHints, falling back to the current palette's darkness when
    // the OS reports nothing.
    static bool resolveDark(const QString &choice);

    // Finds the std plugin directory (the directory that contains
    // themes/dark.toml), or an empty string when none is found. Resolution
    // order is documented in plugins/std/themes/README.md.
    static QString findStdPluginDir();
    static QString themeFilePath(const QString &stdPluginDir, bool dark);

    // The process-wide current theme.
    static Theme &instance();

  private:
    struct AutoRule {
        QString source;
        int lift = 0;
        double alpha = -1.0;
    };

    static const QMap<QString, AutoRule> &autoRules();
    static const QMap<QString, QString> &defaultDarkColors();
    static const QMap<QString, QString> &defaultLightColors();
    static bool parseHex(const QString &text, QColor &out);
    static QColor lifted(const QColor &color, int points, bool dark);
    QColor resolveToken(const QString &token, QMap<QString, QColor> &resolved) const;

    QString m_name;
    bool m_dark = true;
    QMap<QString, QString> m_rawColors;
    mutable QMap<QString, QColor> m_resolvedCache;
    mutable bool m_resolved = false;

    void resolveAll() const;
};

} // namespace esotereel::theme
