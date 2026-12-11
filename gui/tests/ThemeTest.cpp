#include "theme/Theme.h"

#include <QDir>
#include <QFileInfo>
#include <QtTest>

using esotereel::theme::Theme;

// Minimal tests for the theme resolver: the observable contract is that a
// hex value pins its token, "auto" (or a missing key) derives from the base
// tokens, and an invalid value falls back to auto instead of breaking.
class ThemeTest : public QObject {
    Q_OBJECT

  private slots:
    void hexWinsOverAuto() {
        Theme theme;
        QVERIFY(theme.loadFromJson(R"({"name": "T", "type": "dark", "colors": {
            "background": "#1e1e1e", "surface": "#252526", "foreground": "#cccccc",
            "muted": "#6e6e6e", "accent": "#007acc", "error": "#f44747",
            "timeline.clip": "#ff0000"}})"));
        QCOMPARE(theme.color("timeline.clip"), QColor("#ff0000"));
    }

    void autoDerivesFromAccent() {
        Theme theme;
        QVERIFY(theme.loadFromJson(R"({"name": "T", "type": "dark", "colors": {
            "background": "#1e1e1e", "surface": "#252526", "foreground": "#cccccc",
            "muted": "#6e6e6e", "accent": "#007acc", "error": "#f44747"}})"));
        const QColor clip = theme.color("timeline.clip");
        const QColor accent = theme.color("accent");
        QVERIFY(clip.isValid());
        QVERIFY(clip != accent);
        // Dark theme: lift moves lightness towards white.
        QVERIFY(clip.lightnessF() > accent.lightnessF());
        QVERIFY(clip.alpha() == 255);
    }

    void lightThemeLiftsDownward() {
        Theme theme;
        QVERIFY(theme.loadFromJson(R"({"name": "T", "type": "light", "colors": {
            "background": "#ffffff", "surface": "#f3f3f3", "foreground": "#333333",
            "muted": "#8a8a8a", "accent": "#007acc", "error": "#e51400"}})"));
        const QColor clip = theme.color("timeline.clip");
        QVERIFY(clip.lightnessF() < theme.color("accent").lightnessF());
    }

    void invalidValueFallsBackToAuto() {
        Theme broken;
        QVERIFY(broken.loadFromJson(R"({"name": "T", "type": "dark", "colors": {
            "background": "#1e1e1e", "surface": "#252526", "foreground": "#cccccc",
            "muted": "#6e6e6e", "accent": "#007acc", "error": "#f44747",
            "timeline.clip": "not-a-color"}})"));
        Theme plain;
        QVERIFY(plain.loadFromJson(R"({"name": "T", "type": "dark", "colors": {
            "background": "#1e1e1e", "surface": "#252526", "foreground": "#cccccc",
            "muted": "#6e6e6e", "accent": "#007acc", "error": "#f44747"}})"));
        QCOMPARE(broken.color("timeline.clip"), plain.color("timeline.clip"));
    }

    void missingTokenIsAuto() {
        Theme theme;
        QVERIFY(theme.loadFromJson(R"({"name": "T", "type": "dark", "colors": {
            "background": "#1e1e1e", "surface": "#252526", "foreground": "#cccccc",
            "muted": "#6e6e6e", "accent": "#007acc", "error": "#f44747"}})"));
        QCOMPARE(theme.color("timeline.playhead"), theme.color("error"));
        QCOMPARE(theme.color("timeline.selection").alpha(), 64);
        QCOMPARE(theme.color("timeline.clipDragging").alpha(), 51);
    }

    void paletteFollowsBaseTokens() {
        const Theme theme = Theme::defaultDark();
        QCOMPARE(theme.palette().color(QPalette::Window), QColor("#1e1e1e"));
        QCOMPARE(theme.palette().color(QPalette::Highlight), QColor("#007acc"));
        QCOMPARE(theme.palette().color(QPalette::WindowText), QColor("#cccccc"));
    }

    void styleSheetContainsResolvedColors() {
        const Theme theme = Theme::defaultDark();
        QVERIFY(theme.styleSheet().contains("#007acc"));
        QVERIFY(!theme.styleSheet().contains("{{"));
    }

    void resolveDarkHandlesAllChoices() {
        QVERIFY(Theme::resolveDark("Dark"));
        QVERIFY(!Theme::resolveDark("Light"));
        // "System" follows the OS; it must at least resolve without crashing.
        Q_UNUSED(Theme::resolveDark("System"));
        QVERIFY(Theme::resolveDark("dark"));
    }

    void loadsBundledDarkThemeFromFile() {
        const QString path = QFileInfo(QString::fromLatin1(__FILE__)).absolutePath() +
                             "/../../plugins/std/themes/dark.json";
        Theme theme;
        QVERIFY(theme.loadFromFile(path));
        QCOMPARE(theme.name(), QStringLiteral("Dark"));
        QVERIFY(theme.isDark());
        QCOMPARE(theme.color("background"), QColor("#1e1e1e"));
        QCOMPARE(theme.color("accent"), QColor("#007acc"));
    }
};

QTEST_MAIN(ThemeTest)
#include "ThemeTest.moc"
