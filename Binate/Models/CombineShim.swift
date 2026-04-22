// CombineShim.swift
// Provides ObservableObject and @Published stubs on platforms where Combine is unavailable (Linux, Windows).
// On macOS, Combine is imported normally and this file is inert.

#if canImport(Combine)
// macOS: Combine provides ObservableObject and @Published natively.
// Nothing needed here.
#else
import Foundation

/// Stub protocol matching Combine's ObservableObject.
/// On Linux, classes conforming to this are plain classes — no SwiftUI binding.
public protocol ObservableObject: AnyObject {}

/// Stub property wrapper matching Combine's @Published.
/// On Linux, this is a plain stored property — no change notification.
@propertyWrapper
public class Published<Value> {
    public var wrappedValue: Value

    public init(wrappedValue: Value) {
        self.wrappedValue = wrappedValue
    }

    // Projected value ($property) — returns self to avoid compilation errors
    // when code references $someProperty (e.g., Binding($store.value)).
    public var projectedValue: Published<Value> { self }
}
#endif
