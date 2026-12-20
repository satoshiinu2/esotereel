#include "theme/ThemeSettings.h"

#include "ffi/ClientState.h"
#include "ffi/SettingsFiles.h"
#include "theme/Theme.h"

#include <QDebug>

namespace esotereel::theme {

void applyThemeFromSettings(ClientState *state) {
    QString choice = QStringLiteral("System");
    if (state != nullptr) {
        auto result = SettingsFiles::getValue(state, QString::fromLatin1(kSettingKey));
        if (result.isOk()) {
            if (const auto value = result.unwrap().asQString()) {
                choice = *value;
            } else {
                qWarning() << "Theme: core:ui.theme is not a string, using System";
            }
        } else {
            qWarning() << "Theme: cannot read core:ui.theme, using System";
        }
    }

    const bool dark = Theme::resolveDark(choice);
    Theme &theme = Theme::instance();
    const QString stdPluginDir = Theme::findStdPluginDir();
    if (!stdPluginDir.isEmpty()) {
        const QString path = Theme::themeFilePath(stdPluginDir, dark);
        if (!theme.loadFromFile(path)) {
            qWarning() << "Theme: falling back to the built-in default theme";
            theme = dark ? Theme::defaultDark() : Theme::defaultLight();
        }
    } else {
        qWarning() << "Theme: std plugin directory not found, falling back to the built-in default theme";
        theme = dark ? Theme::defaultDark() : Theme::defaultLight();
    }
    theme.applyToApplication();
}

} // namespace esotereel::theme
