import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as QQC2
import org.kde.plasma.plasmoid
import org.kde.plasma.core as PlasmaCore
import org.kde.plasma.plasma5support as Plasma5Support
import org.kde.plasma.private.mpris as Mpris
import org.kde.kirigami as Kirigami

PlasmoidItem {
    id: root

    readonly property color colBg: "#1a1b26"
    readonly property color colSurface: "#16161e"
    readonly property color colCard: "#24283b"
    readonly property color colHover: "#283457"
    readonly property color colBorder: "#2f3549"
    readonly property color colText: "#c0caf5"
    readonly property color colDim: "#a9b1d6"
    readonly property color colMuted: "#565f89"
    readonly property color colAccent: "#7aa2f7"
    readonly property color colCyan: "#7dcfff"
    readonly property color colGreen: "#9ece6a"
    readonly property color colRed: "#f7768e"

    // Event-driven MPRIS2 binding (zero background polling timers / zero idle forks)
    property var vesperPlayer: null
    property bool isLiked: false
    property bool isDisliked: false
    property int actionSeq: 0

    readonly property bool running: vesperPlayer !== null
    readonly property string title: vesperPlayer ? String(vesperPlayer.track || "") : ""
    readonly property string artist: vesperPlayer ? String(vesperPlayer.artist || "") : ""
    readonly property string album: vesperPlayer ? String(vesperPlayer.album || "") : ""
    readonly property bool isPlaying: vesperPlayer !== null && vesperPlayer.playbackStatus === Mpris.PlaybackStatus.Playing
    readonly property string statusText: {
        if (!vesperPlayer) return "Stopped"
        if (vesperPlayer.playbackStatus === Mpris.PlaybackStatus.Playing) return "Playing"
        if (vesperPlayer.playbackStatus === Mpris.PlaybackStatus.Paused) return "Paused"
        return "Stopped"
    }

    readonly property string statusCmd: "\"$HOME/.local/bin/vesper\" status --json"

    switchWidth: Kirigami.Units.gridUnit * 12
    switchHeight: Kirigami.Units.gridUnit * 12
    preferredRepresentation: compactRepresentation

    Plasmoid.icon: "vesper"

    toolTipMainText: {
        if (!running) return "Vesper (Click to launch)"
        if (title.length > 0) return title + (artist.length > 0 ? (" — " + artist) : "")
        return "Vesper — " + statusText
    }
    toolTipSubText: {
        if (!running) return "YouTube Music desktop client"
        var parts = []
        if (album.length > 0) parts.push(album)
        parts.push(statusText)
        if (isLiked) parts.push("Liked")
        if (isDisliked) parts.push("Disliked")
        return parts.join(" · ") + "\nClick icon to show/hide · Middle-click to play/pause"
    }

    Mpris.Mpris2Model {
        id: mprisModel

        function syncVesperPlayer() {
            var CONTAINER_ROLE = Qt.UserRole + 1
            var found = null
            for (var i = 0; i < mprisModel.rowCount(); i++) {
                var p = mprisModel.data(mprisModel.index(i, 0), CONTAINER_ROLE)
                if (p && (p.identity === "Vesper" || p.desktopEntry === "vesper")) {
                    found = p
                    break
                }
            }
            if (root.vesperPlayer !== found) {
                root.vesperPlayer = found
                if (found) {
                    ratingDebounce.restart()
                } else {
                    root.isLiked = false
                    root.isDisliked = false
                }
            }
        }

        Component.onCompleted: syncVesperPlayer()
        onRowsInserted: syncVesperPlayer()
        onRowsRemoved: syncVesperPlayer()
        onModelReset: syncVesperPlayer()
    }

    // Only refreshes like/dislike when MPRIS2 pushes a track or metadata change (0 idle polls)
    Connections {
        target: root.vesperPlayer
        enabled: root.vesperPlayer !== null
        function onTrackChanged() { ratingDebounce.restart() }
        function onMetadataChanged() { ratingDebounce.restart() }
    }

    Timer {
        id: ratingDebounce
        interval: 120
        repeat: false
        onTriggered: root.fetchRating()
    }

    Plasma5Support.DataSource {
        id: execSource
        engine: "executable"
        connectedSources: []

        onNewData: function(sourceName, data) {
            if (sourceName === root.statusCmd) {
                var stdout = String(data["stdout"] || "").trim()
                if (stdout.length > 0) {
                    try {
                        var st = JSON.parse(stdout)
                        root.isLiked = Boolean(st.is_liked)
                        root.isDisliked = Boolean(st.is_disliked)
                    } catch (e) {}
                }
            } else {
                ratingDebounce.restart()
            }
            disconnectSource(sourceName)
        }
    }

    function fetchRating() {
        if (!root.running) return
        execSource.disconnectSource(root.statusCmd)
        execSource.connectSource(root.statusCmd)
    }

    function runAction(subcmd) {
        root.actionSeq += 1
        var cmd = "\"$HOME/.local/bin/vesper\" " + subcmd + " >/dev/null 2>&1 & # " + root.actionSeq
        execSource.connectSource(cmd)
    }

    component PanelBtn: Rectangle {
        id: btn
        property string iconName: ""
        property string fallbackText: ""
        property color fgColor: root.colDim
        property color hoverFg: root.colText
        property bool activeHighlight: false
        property color activeBg: Qt.rgba(122/255, 162/255, 247/255, 0.20)
        property string tip: ""
        signal clicked()

        implicitWidth: 22
        implicitHeight: 22
        Layout.preferredWidth: 22
        Layout.preferredHeight: 22
        radius: 5
        color: ma.containsMouse ? root.colHover : (activeHighlight ? activeBg : "transparent")

        Kirigami.Icon {
            visible: btn.iconName.length > 0
            anchors.centerIn: parent
            width: 14
            height: 14
            source: btn.iconName
            isMask: true
            color: ma.containsMouse ? btn.hoverFg : btn.fgColor
        }

        QQC2.Label {
            visible: btn.iconName.length === 0
            anchors.centerIn: parent
            text: btn.fallbackText
            color: ma.containsMouse ? btn.hoverFg : btn.fgColor
            font.pixelSize: 12
            font.weight: btn.activeHighlight ? Font.Bold : Font.Normal
        }

        MouseArea {
            id: ma
            anchors.fill: parent
            hoverEnabled: true
            cursorShape: Qt.PointingHandCursor
            onClicked: btn.clicked()
        }

        QQC2.ToolTip.visible: ma.containsMouse && btn.tip.length > 0
        QQC2.ToolTip.delay: 450
        QQC2.ToolTip.text: btn.tip
    }

    // Transparent Item so panel-colorizer draws the matching Tokyo Night pill cleanly
    compactRepresentation: Item {
        implicitWidth: compactRow.implicitWidth + 10
        implicitHeight: compactRow.implicitHeight + 4
        Layout.minimumWidth: compactRow.implicitWidth + 8
        Layout.preferredWidth: compactRow.implicitWidth + 10

        RowLayout {
            id: compactRow
            anchors.centerIn: parent
            spacing: 4

            // Vesper toggle/launch button
            Rectangle {
                implicitWidth: brandRow.implicitWidth + 8
                implicitHeight: 22
                Layout.preferredWidth: implicitWidth
                Layout.preferredHeight: 22
                radius: 5
                color: brandMa.containsMouse ? root.colHover : "transparent"

                RowLayout {
                    id: brandRow
                    anchors.centerIn: parent
                    spacing: 4

                    Kirigami.Icon {
                        Layout.preferredWidth: 15
                        Layout.preferredHeight: 15
                        source: "vesper"
                        opacity: root.running ? 1.0 : 0.65
                    }

                    QQC2.Label {
                        visible: !root.running
                        text: "Vesper"
                        color: brandMa.containsMouse ? root.colAccent : root.colDim
                        font.pixelSize: 11
                        font.weight: Font.DemiBold
                    }
                }

                MouseArea {
                    id: brandMa
                    anchors.fill: parent
                    hoverEnabled: true
                    cursorShape: Qt.PointingHandCursor
                    acceptedButtons: Qt.LeftButton | Qt.MiddleButton
                    onClicked: function(mouse) {
                        if (mouse.button === Qt.MiddleButton && root.vesperPlayer) {
                            root.vesperPlayer.PlayPause()
                        } else {
                            root.runAction("toggle")
                        }
                    }
                }
            }

            // Quick Vesper-only actions (complements plasmusic-toolbar without duplicating title)
            PanelBtn {
                visible: root.running && root.title.length > 0
                iconName: "rating"
                fgColor: root.isLiked ? root.colGreen : root.colDim
                hoverFg: root.colGreen
                activeHighlight: root.isLiked
                activeBg: Qt.rgba(158/255, 206/255, 106/255, 0.20)
                tip: root.isLiked ? "Unlike track" : "Like track (Meta+Alt+L)"
                onClicked: root.runAction("like")
            }

            PanelBtn {
                visible: root.running && root.title.length > 0
                iconName: "dialog-cancel"
                fgColor: root.isDisliked ? root.colRed : root.colDim
                hoverFg: root.colRed
                activeHighlight: root.isDisliked
                activeBg: Qt.rgba(247/255, 118/255, 142/255, 0.20)
                tip: "Dislike & skip (Meta+Alt+D)"
                onClicked: root.runAction("dislike")
            }

            PanelBtn {
                visible: root.running
                iconName: "audio-input-microphone"
                fgColor: root.colCyan
                hoverFg: root.colAccent
                tip: "Identify system audio (Meta+Alt+S)"
                onClicked: root.runAction("identify")
            }
        }
    }

    fullRepresentation: Rectangle {
        color: root.colBg
        radius: 10
        border.width: 1
        border.color: root.colBorder

        Layout.preferredWidth: 300
        Layout.preferredHeight: 150
        Layout.minimumWidth: 260
        Layout.minimumHeight: 130

        ColumnLayout {
            anchors.fill: parent
            anchors.margins: 12
            spacing: 8

            QQC2.Label {
                Layout.fillWidth: true
                elide: Text.ElideRight
                text: root.title.length > 0 ? root.title : (root.running ? "Vesper — Idle" : "Vesper is not running")
                color: root.colText
                font.pixelSize: 13
                font.weight: Font.Bold
            }

            QQC2.Label {
                Layout.fillWidth: true
                elide: Text.ElideRight
                visible: root.artist.length > 0
                text: root.artist + (root.album.length > 0 ? (" · " + root.album) : "")
                color: root.colDim
                font.pixelSize: 11
            }

            RowLayout {
                Layout.fillWidth: true
                spacing: 6

                PanelBtn {
                    iconName: "media-skip-backward"
                    tip: "Previous"
                    onClicked: {
                        if (root.vesperPlayer) root.vesperPlayer.Previous()
                        else root.runAction("prev")
                    }
                }
                PanelBtn {
                    iconName: root.isPlaying ? "media-playback-pause" : "media-playback-start"
                    fgColor: root.colAccent
                    activeHighlight: root.isPlaying
                    tip: root.isPlaying ? "Pause" : "Play"
                    onClicked: {
                        if (root.vesperPlayer) root.vesperPlayer.PlayPause()
                        else root.runAction("play-pause")
                    }
                }
                PanelBtn {
                    iconName: "media-skip-forward"
                    tip: "Next"
                    onClicked: {
                        if (root.vesperPlayer) root.vesperPlayer.Next()
                        else root.runAction("next")
                    }
                }
                Item { Layout.fillWidth: true }
                PanelBtn {
                    iconName: "rating"
                    fgColor: root.isLiked ? root.colGreen : root.colDim
                    activeHighlight: root.isLiked
                    tip: "Like"
                    onClicked: root.runAction("like")
                }
                PanelBtn {
                    iconName: "dialog-cancel"
                    fgColor: root.isDisliked ? root.colRed : root.colDim
                    activeHighlight: root.isDisliked
                    tip: "Dislike & Skip"
                    onClicked: root.runAction("dislike")
                }
                PanelBtn {
                    iconName: "audio-input-microphone"
                    fgColor: root.colCyan
                    tip: "Identify track"
                    onClicked: root.runAction("identify")
                }
            }
        }
    }
}
