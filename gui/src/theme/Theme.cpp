#include "theme/Theme.h"

#include "esotereel_gui_helper.h"
#include "ffi/StringView.h"

#include <QApplication>
#include <QCoreApplication>
#include <QDir>
#include <QFile>
#include <QGuiApplication>
#include <QStyle>
#include <QStyleFactory>
#include <QStyleHints>
#include <QWidget>
#include <QtGlobal>
#include <algorithm>

namespace esotereel::theme {
namespace {

// The QSS template. `{{token}}` placeholders are replaced with the
// resolved token colors when the theme is applied. Only rules that cannot
// be expressed through QPalette live here; everything else follows the
// palette (including the dock tabs, which read palette() roles).
const char *kStyleSheetTemplate = R"QSS(QToolTip {
    background-color: {{surface}};
    color: {{foreground}};
    border: 1px solid {{muted}};
}
QMenu::item:selected {
    background-color: {{accent}};
    color: #ffffff;
}
)QSS";

QColor withAlpha(const QColor &color, double alpha) {
    QColor result = color;
    result.setAlphaF(std::clamp(alpha, 0.0, 1.0));
    return result;
}

} // namespace

const QMap<QString, Theme::AutoRule> &Theme::autoRules() {
    static const QMap<QString, AutoRule> rules = {
        {QStringLiteral("timeline.clip"), {QStringLiteral("accent"), 10, -1.0}},
        {QStringLiteral("timeline.clipBorder"), {QStringLiteral("timeline.clip"), 12, -1.0}},
        {QStringLiteral("timeline.clipSelected"), {QStringLiteral("timeline.clip"), 20, -1.0}},
        {QStringLiteral("timeline.clipSelectedBorder"),
         {QStringLiteral("timeline.clipSelected"), 12, -1.0}},
        {QStringLiteral("timeline.clipDragging"), {QStringLiteral("timeline.clip"), 0, 0.2}},
        {QStringLiteral("timeline.clipDraggingBorder"),
         {QStringLiteral("timeline.clipBorder"), 0, 0.2}},
        {QStringLiteral("timeline.clipGhost"), {QStringLiteral("timeline.clip"), 0, 0.7}},
        {QStringLiteral("timeline.selection"), {QStringLiteral("accent"), 0, 0.25}},
        {QStringLiteral("timeline.selectionBorder"), {QStringLiteral("accent"), 12, -1.0}},
        {QStringLiteral("timeline.playhead"), {QStringLiteral("error"), 0, -1.0}},
        {QStringLiteral("timeline.dragWrong"), {QStringLiteral("error"), 0, 0.7}},
        {QStringLiteral("timeline.dragWrongBorder"), {QStringLiteral("error"), 12, -1.0}},
    };
    return rules;
}

const QMap<QString, QString> &Theme::defaultDarkColors() {
    static const QMap<QString, QString> colors = {
        {QStringLiteral("background"), QStringLiteral("#1e1e1e")},
        {QStringLiteral("surface"), QStringLiteral("#252526")},
        {QStringLiteral("foreground"), QStringLiteral("#cccccc")},
        {QStringLiteral("muted"), QStringLiteral("#6e6e6e")},
        {QStringLiteral("accent"), QStringLiteral("#007acc")},
        {QStringLiteral("error"), QStringLiteral("#f44747")},
    };
    return colors;
}

const QMap<QString, QString> &Theme::defaultLightColors() {
    static const QMap<QString, QString> colors = {
        {QStringLiteral("background"), QStringLiteral("#ffffff")},
        {QStringLiteral("surface"), QStringLiteral("#f3f3f3")},
        {QStringLiteral("foreground"), QStringLiteral("#333333")},
        {QStringLiteral("muted"), QStringLiteral("#8a8a8a")},
        {QStringLiteral("accent"), QStringLiteral("#007acc")},
        {QStringLiteral("error"), QStringLiteral("#e51400")},
    };
    return colors;
}

Theme Theme::defaultDark() {
    Theme theme;
    theme.m_name = QStringLiteral("Dark");
    theme.m_dark = true;
    theme.m_rawColors = defaultDarkColors();
    return theme;
}

Theme Theme::defaultLight() {
    Theme theme;
    theme.m_name = QStringLiteral("Light");
    theme.m_dark = false;
    theme.m_rawColors = defaultLightColors();
    return theme;
}

bool Theme::parseHex(const QString &text, QColor &out) {
    if (!text.startsWith(QLatin1Char('#'))) {
        return false;
    }
    const QColor parsed(text);
    if (!parsed.isValid()) {
        return false;
    }
    out = parsed;
    return true;
}

QColor Theme::lifted(const QColor &color, int points, bool dark) {
    if (points == 0) {
        return color;
    }
    qreal hue = 0.0;
    qreal saturation = 0.0;
    qreal lightness = 0.0;
    qreal alpha = 0.0;
    // getHslF takes float* even when qreal is double.
    float hueF = 0.0F;
    float saturationF = 0.0F;
    float lightnessF = 0.0F;
    float alphaF = 0.0F;
    color.getHslF(&hueF, &saturationF, &lightnessF, &alphaF);
    hue = hueF;
    saturation = saturationF;
    lightness = lightnessF;
    alpha = alphaF;
    if (hue < 0.0) {
        hue = 0.0;
    }
    const qreal delta = static_cast<qreal>(points) / 100.0;
    lightness = std::clamp(lightness + (dark ? delta : -delta), 0.0, 1.0);
    QColor result;
    result.setHslF(hue, saturation, lightness, alpha);
    return result;
}

bool Theme::loadFromToml(const QByteArray &toml) {
    // Parsing and flattening nested [colors.*] tables into dotted token
    // names happens in Rust (gui-lib, over the gui-lib-c FFI); this side only receives structured
    // token/value pairs and resolves them.
    auto result = esotereel_gui_helper::theme_parse_toml(StringView::fromQUtf8String(toml));
    if (!result.is_ok) {
        qWarning() << "Theme: invalid theme TOML:" << OwnedString::intoQString(result.value.err);
        return false;
    }
    auto &parsed = result.value.ok;
    for (std::size_t i = 0; i < parsed.warnings.len; ++i) {
        qWarning() << "Theme:" << OwnedString::intoQString(parsed.warnings.ptr[i]);
    }
    parsed.warnings.free_fn(&parsed.warnings);

    QString type = OwnedString::intoQString(parsed.theme_type);
    if (type.isEmpty()) {
        type = QStringLiteral("dark");
    }
    if (type != QStringLiteral("dark") && type != QStringLiteral("light")) {
        qWarning() << "Theme: unknown theme type" << type << ", assuming dark";
    }

    QMap<QString, QString> rawColors;
    for (std::size_t i = 0; i < parsed.colors.len; ++i) {
        rawColors.insert(OwnedString::intoQString(parsed.colors.ptr[i].token),
                         OwnedString::intoQString(parsed.colors.ptr[i].value));
    }
    parsed.colors.free_fn(&parsed.colors);

    const QString name = OwnedString::intoQString(parsed.name);
    m_name = name.isEmpty() ? (type == QStringLiteral("light") ? QStringLiteral("Light")
                                                               : QStringLiteral("Dark"))
                            : name;
    m_dark = type != QStringLiteral("light");
    m_rawColors = rawColors;
    m_resolved = false;
    m_resolvedCache.clear();
    return true;
}

bool Theme::loadFromFile(const QString &path) {
    QFile file(path);
    if (!file.open(QIODevice::ReadOnly | QIODevice::Text)) {
        qWarning() << "Theme: cannot open theme file" << path;
        return false;
    }
    return loadFromToml(file.readAll());
}

QColor Theme::resolveToken(const QString &token, QMap<QString, QColor> &resolved) const {
    if (resolved.contains(token)) {
        return resolved.value(token);
    }

    const QString raw = m_rawColors.value(token);
    QColor parsed;
    if (!raw.isEmpty() && raw != QStringLiteral("auto")) {
        if (parseHex(raw, parsed)) {
            resolved.insert(token, parsed);
            return parsed;
        }
        qWarning() << "Theme: invalid color" << raw << "for token" << token << ", falling back to auto";
    }

    const auto rules = autoRules();
    if (rules.contains(token)) {
        const AutoRule rule = rules.value(token);
        QColor base = resolveToken(rule.source, resolved);
        if (rule.lift != 0) {
            base = lifted(base, rule.lift, m_dark);
        }
        if (rule.alpha >= 0.0) {
            base = withAlpha(base, rule.alpha);
        }
        resolved.insert(token, base);
        return base;
    }

    // Unknown token, or a base token with no usable value: fall back to the
    // built-in foreground for this theme type. (The auto rules form a DAG
    // by construction, so no cycle guard is needed here.)
    const QMap<QString, QString> &defaults = m_dark ? defaultDarkColors() : defaultLightColors();
    QColor fallback;
    if (!parseHex(defaults.value(QStringLiteral("foreground")), fallback)) {
        fallback = QColor(Qt::white);
    }
    qWarning() << "Theme: unknown token" << token << ", falling back to foreground";
    resolved.insert(token, fallback);
    return fallback;
}

void Theme::resolveAll() const {
    if (m_resolved) {
        return;
    }
    m_resolvedCache.clear();
    // Fill the base tokens first (from the file, or the built-in defaults
    // for this theme type when missing/invalid).
    const QMap<QString, QString> &defaults = m_dark ? defaultDarkColors() : defaultLightColors();
    for (auto it = defaults.constBegin(); it != defaults.constEnd(); ++it) {
        QColor parsed;
        const QString raw = m_rawColors.value(it.key());
        if (!raw.isEmpty() && raw != QStringLiteral("auto") && parseHex(raw, parsed)) {
            m_resolvedCache.insert(it.key(), parsed);
        } else {
            if (!raw.isEmpty() && raw != QStringLiteral("auto")) {
                qWarning() << "Theme: invalid color" << raw << "for token" << it.key()
                           << ", using built-in default";
            }
            QColor fallback;
            if (parseHex(it.value(), fallback)) {
                m_resolvedCache.insert(it.key(), fallback);
            }
        }
    }
    // Resolve every semantic token with an auto rule, plus any other token
    // the file pinned with a hex value. Unknown tokens are ignored with a
    // warning instead of being resolved.
    const QMap<QString, AutoRule> rules = autoRules();
    for (auto it = rules.constBegin(); it != rules.constEnd(); ++it) {
        resolveToken(it.key(), m_resolvedCache);
    }
    for (auto it = m_rawColors.constBegin(); it != m_rawColors.constEnd(); ++it) {
        if (defaults.contains(it.key()) || rules.contains(it.key())) {
            resolveToken(it.key(), m_resolvedCache);
        } else {
            qWarning() << "Theme: unknown token" << it.key() << ", ignoring it";
        }
    }
    m_resolved = true;
}

QColor Theme::color(const QString &token) const {
    resolveAll();
    if (m_resolvedCache.contains(token)) {
        return m_resolvedCache.value(token);
    }
    return resolveToken(token, m_resolvedCache);
}

QPalette Theme::palette() const {
    const QColor background = color(QStringLiteral("background"));
    const QColor surface = color(QStringLiteral("surface"));
    const QColor foreground = color(QStringLiteral("foreground"));
    const QColor muted = color(QStringLiteral("muted"));
    const QColor accent = color(QStringLiteral("accent"));
    const QColor error = color(QStringLiteral("error"));

    QPalette palette;
    const auto setRole = [&palette](QPalette::ColorGroup group, QPalette::ColorRole role, const QColor &c) {
        palette.setColor(group, role, c);
    };
    const QPalette::ColorGroup groups[] = {QPalette::Active, QPalette::Inactive};
    for (QPalette::ColorGroup group : groups) {
        setRole(group, QPalette::Window, background);
        setRole(group, QPalette::WindowText, foreground);
        setRole(group, QPalette::Base, surface);
        setRole(group, QPalette::AlternateBase, background);
        setRole(group, QPalette::Text, foreground);
        setRole(group, QPalette::Button, surface);
        setRole(group, QPalette::ButtonText, foreground);
        setRole(group, QPalette::BrightText, error);
        setRole(group, QPalette::ToolTipBase, surface);
        setRole(group, QPalette::ToolTipText, foreground);
        setRole(group, QPalette::Highlight, accent);
        setRole(group, QPalette::HighlightedText, QColor(Qt::white));
        setRole(group, QPalette::Link, accent);
        setRole(group, QPalette::LinkVisited, accent);
        setRole(group, QPalette::Mid, muted);
        setRole(group, QPalette::Dark, muted.darker(120));
        setRole(group, QPalette::Light, surface.lighter(110));
        setRole(group, QPalette::Shadow, background.darker(120));
    }
    setRole(QPalette::Disabled, QPalette::WindowText, muted);
    setRole(QPalette::Disabled, QPalette::Text, muted);
    setRole(QPalette::Disabled, QPalette::ButtonText, muted);
    setRole(QPalette::Disabled, QPalette::Highlight, muted);
    setRole(QPalette::Disabled, QPalette::HighlightedText, muted);
    return palette;
}

QString Theme::styleSheet() const {
    QString sheet = QString::fromLatin1(kStyleSheetTemplate);
    const QStringList tokens = {QStringLiteral("background"), QStringLiteral("surface"),
                                QStringLiteral("foreground"), QStringLiteral("muted"),
                                QStringLiteral("accent"), QStringLiteral("error")};
    for (const QString &token : tokens) {
        sheet.replace(QStringLiteral("{{%1}}").arg(token), color(token).name());
    }
    return sheet;
}

void Theme::applyToApplication() const {
    if (qApp == nullptr) {
        return;
    }
    if (QStyle *fusion = QStyleFactory::create(QStringLiteral("Fusion"))) {
        qApp->setStyle(fusion);
    }
    qApp->setPalette(palette());
    qApp->setStyleSheet(styleSheet());
    // Re-polish every widget so the new palette/stylesheet takes effect
    // without a restart.
    for (QWidget *widget : qApp->allWidgets()) {
        if (widget->style() != nullptr) {
            widget->style()->unpolish(widget);
            widget->style()->polish(widget);
        }
        widget->update();
    }
}

bool Theme::resolveDark(const QString &choice) {
    if (choice.compare(QStringLiteral("Dark"), Qt::CaseInsensitive) == 0) {
        return true;
    }
    if (choice.compare(QStringLiteral("Light"), Qt::CaseInsensitive) == 0) {
        return false;
    }
    // "System" (and anything unrecognized): follow the OS color scheme.
    if (QGuiApplication::styleHints() != nullptr) {
        switch (QGuiApplication::styleHints()->colorScheme()) {
        case Qt::ColorScheme::Dark: {
            return true;
        }
        case Qt::ColorScheme::Light: {
            return false;
        }
        case Qt::ColorScheme::Unknown: {
            break;
        }
        }
    }
    // The OS reports nothing: fall back to the current palette's darkness.
    return QGuiApplication::palette().color(QPalette::Window).lightness() < 128;
}

QString Theme::findStdPluginDir() {
    const auto hasThemes = [](const QString &stdDir) {
        return QFile::exists(QDir(stdDir).filePath(QStringLiteral("themes/dark.toml")));
    };
    const auto check = [&hasThemes](const QString &candidate) -> QString {
        if (!candidate.isEmpty() && hasThemes(candidate)) {
            return QDir::cleanPath(candidate);
        }
        return QString();
    };

    // 1. ESOTEREEL_PLUGIN_DIR: either the std plugin itself (smoke-test.sh)
    //    or the plugins root (.vscode/launch.json, .zed/debug.json), or the
    //    installed std_plugins root.
    const QString envDir = qEnvironmentVariable("ESOTEREEL_PLUGIN_DIR");
    if (!envDir.isEmpty()) {
        QString found = check(envDir);
        if (!found.isEmpty()) {
            return found;
        }
        found = check(QDir(envDir).filePath(QStringLiteral("std")));
        if (!found.isEmpty()) {
            return found;
        }
        found = check(QDir(envDir).filePath(QStringLiteral("std_plugins/std")));
        if (!found.isEmpty()) {
            return found;
        }
    }

    // 2. Next to the executable (development builds: build/cmake/…).
    const QString exeDir = QCoreApplication::applicationDirPath();
    const QStringList exeRelatives = {QStringLiteral("../../plugins/std"),
                                      QStringLiteral("../plugins/std"),
                                      QStringLiteral("plugins/std"),
                                      QStringLiteral("std_plugins/std"),
                                      QStringLiteral("../../std_plugins/std")};
    for (const QString &relative : exeRelatives) {
        QString found = check(QDir(exeDir).filePath(relative));
        if (!found.isEmpty()) {
            return found;
        }
    }

    // 3. Installed layout: $APPDIR/usr/share/esotereel/std_plugins/std,
    //    mirroring Directories::install_dir() in lib/src/dirs.rs.
    const QString appDir = qEnvironmentVariable("APPDIR");
    if (!appDir.isEmpty()) {
        QString found =
            check(QDir(appDir).filePath(QStringLiteral("usr/share/esotereel/std_plugins/std")));
        if (!found.isEmpty()) {
            return found;
        }
    }
    return QString();
}

QString Theme::themeFilePath(const QString &stdPluginDir, bool dark) {
    return QDir(stdPluginDir).filePath(
        QStringLiteral("themes/%1.toml").arg(dark ? QStringLiteral("dark") : QStringLiteral("light")));
}

Theme &Theme::instance() {
    static Theme theme = Theme::defaultDark();
    return theme;
}

} // namespace esotereel::theme
