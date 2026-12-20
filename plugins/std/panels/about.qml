import QtQuick
import QtQuick.Controls

Rectangle {
    color: palette.window
    implicitWidth: 360
    implicitHeight: 240

    Column {
        anchors.centerIn: parent
        spacing: 8

        Label {
            anchors.horizontalCenter: parent.horizontalCenter
            text: "Esotereel"
            font.pixelSize: 28
            font.bold: true
        }
        Label {
            anchors.horizontalCenter: parent.horizontalCenter
            text: "ANTI-PAYWALL — Features shouldn't be locked behind subscriptions."
            wrapMode: Text.WordWrap
        }
        Label {
            anchors.horizontalCenter: parent.horizontalCenter
            text: "Keybindings and action layout are editable in Settings > Actions."
            wrapMode: Text.WordWrap
        }
    }
}
