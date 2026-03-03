import SwiftUI

/// Carries a boolean state alongside a toggle closure, used for menu items
/// that need to reflect and change on/off state (e.g., "Show/Hide Hex View").
struct ToggleFocusedAction {
    let isOn: Bool
    let toggle: () -> Void
}

// MARK: - FocusedValueKeys

struct SendFunctionKey: FocusedValueKey {
    typealias Value = (Data) -> Void
}

struct CloseSessionKey: FocusedValueKey {
    typealias Value = () -> Void
}

struct ToggleHexViewKey: FocusedValueKey {
    typealias Value = ToggleFocusedAction
}

struct ToggleDecoderViewKey: FocusedValueKey {
    typealias Value = ToggleFocusedAction
}

struct ReconnectKey: FocusedValueKey {
    typealias Value = () -> Void
}

struct SendBreakKey: FocusedValueKey {
    typealias Value = () -> Void
}

struct SendFileKey: FocusedValueKey {
    typealias Value = () -> Void
}

struct ToggleLoggingKey: FocusedValueKey {
    typealias Value = ToggleFocusedAction
}

struct ToggleScriptPanelKey: FocusedValueKey {
    typealias Value = ToggleFocusedAction
}

struct IsSessionConnectedKey: FocusedValueKey {
    typealias Value = Bool
}

struct ToggleAutoReconnectKey: FocusedValueKey {
    typealias Value = ToggleFocusedAction
}

enum FileTransferAction {
    case xmodemSend, xmodemReceive
    case ymodemSend, ymodemReceive
    case zmodemSend, zmodemReceive
}

struct FileTransferKey: FocusedValueKey {
    typealias Value = (FileTransferAction) -> Void
}

struct IsTransferIdleKey: FocusedValueKey {
    typealias Value = Bool
}

// MARK: - FocusedValues Extension

extension FocusedValues {
    var sendFunction: SendFunctionKey.Value? {
        get { self[SendFunctionKey.self] }
        set { self[SendFunctionKey.self] = newValue }
    }

    var closeSession: CloseSessionKey.Value? {
        get { self[CloseSessionKey.self] }
        set { self[CloseSessionKey.self] = newValue }
    }

    var toggleHexView: ToggleHexViewKey.Value? {
        get { self[ToggleHexViewKey.self] }
        set { self[ToggleHexViewKey.self] = newValue }
    }

    var toggleDecoderView: ToggleDecoderViewKey.Value? {
        get { self[ToggleDecoderViewKey.self] }
        set { self[ToggleDecoderViewKey.self] = newValue }
    }

    var reconnect: ReconnectKey.Value? {
        get { self[ReconnectKey.self] }
        set { self[ReconnectKey.self] = newValue }
    }

    var sendBreak: SendBreakKey.Value? {
        get { self[SendBreakKey.self] }
        set { self[SendBreakKey.self] = newValue }
    }

    var sendFile: SendFileKey.Value? {
        get { self[SendFileKey.self] }
        set { self[SendFileKey.self] = newValue }
    }

    var toggleLogging: ToggleLoggingKey.Value? {
        get { self[ToggleLoggingKey.self] }
        set { self[ToggleLoggingKey.self] = newValue }
    }

    var toggleScriptPanel: ToggleScriptPanelKey.Value? {
        get { self[ToggleScriptPanelKey.self] }
        set { self[ToggleScriptPanelKey.self] = newValue }
    }

    var isSessionConnected: IsSessionConnectedKey.Value? {
        get { self[IsSessionConnectedKey.self] }
        set { self[IsSessionConnectedKey.self] = newValue }
    }

    var toggleAutoReconnect: ToggleAutoReconnectKey.Value? {
        get { self[ToggleAutoReconnectKey.self] }
        set { self[ToggleAutoReconnectKey.self] = newValue }
    }

    var fileTransfer: FileTransferKey.Value? {
        get { self[FileTransferKey.self] }
        set { self[FileTransferKey.self] = newValue }
    }

    var isTransferIdle: IsTransferIdleKey.Value? {
        get { self[IsTransferIdleKey.self] }
        set { self[IsTransferIdleKey.self] = newValue }
    }
}
