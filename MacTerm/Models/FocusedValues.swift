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
}
