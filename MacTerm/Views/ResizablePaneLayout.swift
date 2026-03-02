import SwiftUI

/// A horizontal layout of N panes separated by draggable splitters.
///
/// Usage:
/// ```
/// ResizablePaneLayout(panes: [
///     .pane(id: "terminal", collapsible: false, minWidth: 200, weight: 3) { terminalView },
///     .pane(id: "hex", visible: $showHex, minWidth: 150, weight: 2) { hexView },
///     .pane(id: "decoder", visible: $showDecoder, minWidth: 150, weight: 2) { decoderView },
/// ])
/// ```
struct ResizablePaneLayout: View {
    let panes: [PaneItem]

    /// Cumulative splitter positions (0.0–1.0) for N visible panes → N-1 fractions.
    @State private var fractions: [CGFloat] = []
    /// Anchored fractions at drag start.
    @State private var anchors: [CGFloat] = []
    /// Tracks which panes are currently visible (by id) so we can detect changes.
    @State private var lastVisibleIDs: [String] = []

    private let collapseThreshold: CGFloat = 60

    var body: some View {
        GeometryReader { geo in
            let visiblePanes = panes.filter { $0.isVisible }
            let totalWidth = geo.size.width
            let splitterCount = CGFloat(max(visiblePanes.count - 1, 0))
            let available = totalWidth - splitterCount * PaneSplitter.width

            HStack(spacing: 0) {
                ForEach(Array(visiblePanes.enumerated()), id: \.element.id) { index, pane in
                    if index > 0 {
                        PaneSplitter(
                            onDrag: { delta in
                                handleDrag(index: index - 1, delta: delta, totalAvailable: available)
                            },
                            onDragEnd: {
                                handleDragEnd(index: index - 1, totalAvailable: available)
                            }
                        )
                    }
                    pane.content()
                        .frame(width: paneWidth(index: index, count: visiblePanes.count, available: available))
                }
            }
            .onChange(of: visibleIDs) { newIDs in
                if newIDs != lastVisibleIDs {
                    lastVisibleIDs = newIDs
                    rebuildFractions()
                }
            }
            .onAppear {
                lastVisibleIDs = visibleIDs
                rebuildFractions()
            }
        }
    }

    // MARK: - Visible Pane Tracking

    private var visibleIDs: [String] {
        panes.filter { $0.isVisible }.map { $0.id }
    }

    // MARK: - Fraction Management

    /// Rebuild fractions from weights of currently visible panes.
    private func rebuildFractions() {
        let visible = panes.filter { $0.isVisible }
        guard visible.count > 1 else {
            fractions = []
            anchors = []
            return
        }
        let totalWeight = visible.map(\.weight).reduce(0, +)
        guard totalWeight > 0 else { return }

        var cumulative: CGFloat = 0
        var newFractions: [CGFloat] = []
        for i in 0..<(visible.count - 1) {
            cumulative += visible[i].weight / totalWeight
            newFractions.append(cumulative)
        }
        fractions = newFractions
        anchors = newFractions
    }

    // MARK: - Pane Width Calculation

    private func paneWidth(index: Int, count: Int, available: CGFloat) -> CGFloat {
        guard count > 1, !fractions.isEmpty else {
            return max(available, 0)
        }
        let fraction: CGFloat
        if index == 0 {
            fraction = fractions[0]
        } else if index < fractions.count {
            fraction = fractions[index] - fractions[index - 1]
        } else {
            fraction = 1.0 - fractions[fractions.count - 1]
        }
        return max(fraction * available, 0)
    }

    // MARK: - Drag Handling

    private func handleDrag(index: Int, delta: CGFloat, totalAvailable: CGFloat) {
        guard index < anchors.count, totalAvailable > 0 else { return }

        // Save anchors at drag start if needed
        if anchors != fractions {
            // anchors are already set from last drag end or rebuild
        }

        let deltaFraction = delta / totalAvailable
        var newFraction = anchors[index] + deltaFraction

        // Enforce minimum widths
        let visible = panes.filter { $0.isVisible }

        // Left pane minimum
        let leftMin = visible[index].minWidth / totalAvailable
        let leftBound: CGFloat = index > 0 ? fractions[index - 1] + leftMin : leftMin
        newFraction = max(newFraction, leftBound)

        // Right pane minimum
        let rightMin = visible[index + 1].minWidth / totalAvailable
        let rightBound: CGFloat = index + 1 < fractions.count ? fractions[index + 1] - rightMin : 1.0 - rightMin
        newFraction = min(newFraction, rightBound)

        // Allow dragging past minimums for snap-to-collapse (collapsible panes only)
        // but clamp to a small margin so it doesn't go negative
        if visible[index].collapsible {
            let collapseLeft = index > 0 ? fractions[index - 1] + 0.005 : 0.005
            newFraction = max(newFraction, collapseLeft)
        }
        if visible[index + 1].collapsible {
            let collapseRight = index + 1 < fractions.count ? fractions[index + 1] - 0.005 : 0.995
            newFraction = min(newFraction, collapseRight)
        }

        fractions[index] = newFraction
    }

    private func handleDragEnd(index: Int, totalAvailable: CGFloat) {
        let visible = panes.filter { $0.isVisible }
        guard index < fractions.count else { return }

        // Check left pane for collapse
        let leftWidth: CGFloat
        if index == 0 {
            leftWidth = fractions[0] * totalAvailable
        } else {
            leftWidth = (fractions[index] - fractions[index - 1]) * totalAvailable
        }
        if visible[index].collapsible && leftWidth < collapseThreshold {
            withAnimation(.easeInOut(duration: 0.15)) {
                visible[index].hide()
            }
            // Fractions will rebuild via onChange
            return
        }

        // Check right pane for collapse
        let rightWidth: CGFloat
        if index + 1 < fractions.count {
            rightWidth = (fractions[index + 1] - fractions[index]) * totalAvailable
        } else {
            rightWidth = (1.0 - fractions[index]) * totalAvailable
        }
        if visible[index + 1].collapsible && rightWidth < collapseThreshold {
            withAnimation(.easeInOut(duration: 0.15)) {
                visible[index + 1].hide()
            }
            // Fractions will rebuild via onChange
            return
        }

        // Snap anchors to current fractions for next drag
        anchors = fractions
    }
}

// MARK: - PaneItem

/// Descriptor for a single pane in the layout.
struct PaneItem: Identifiable {
    let id: String
    let collapsible: Bool
    let minWidth: CGFloat
    let weight: CGFloat
    let content: () -> AnyView

    /// External visibility binding (nil for always-visible panes).
    private let visibilityBinding: Binding<Bool>?

    var isVisible: Bool {
        visibilityBinding?.wrappedValue ?? true
    }

    func hide() {
        visibilityBinding?.wrappedValue = false
    }

    /// Create a pane that is always visible (primary pane).
    static func pane<Content: View>(
        id: String,
        collapsible: Bool = false,
        minWidth: CGFloat = 200,
        weight: CGFloat = 1,
        @ViewBuilder content: @escaping () -> Content
    ) -> PaneItem {
        PaneItem(
            id: id,
            collapsible: collapsible,
            minWidth: minWidth,
            weight: weight,
            content: { AnyView(content()) },
            visibilityBinding: nil
        )
    }

    /// Create a pane with a visibility binding (collapsible side pane).
    static func pane<Content: View>(
        id: String,
        visible: Binding<Bool>,
        collapsible: Bool = true,
        minWidth: CGFloat = 150,
        weight: CGFloat = 1,
        @ViewBuilder content: @escaping () -> Content
    ) -> PaneItem {
        PaneItem(
            id: id,
            collapsible: collapsible,
            minWidth: minWidth,
            weight: weight,
            content: { AnyView(content()) },
            visibilityBinding: visible
        )
    }
}
