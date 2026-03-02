import SwiftUI

/// A vertical draggable splitter for resizing horizontal panes.
/// Visual style matches ScriptPanelView's vertical splitter:
/// 1px separator line + 3×36px rounded drag handle in an 8px-wide hit area.
struct PaneSplitter: View {
    static let width: CGFloat = 8

    var onDrag: (CGFloat) -> Void
    var onDragEnd: () -> Void

    var body: some View {
        ZStack {
            Rectangle()
                .fill(Color(nsColor: .separatorColor))
                .frame(width: 1)
            VStack {
                Spacer()
                RoundedRectangle(cornerRadius: 1.5)
                    .fill(Color.secondary.opacity(0.5))
                    .frame(width: 3, height: 36)
                Spacer()
            }
        }
        .frame(width: Self.width)
        .contentShape(Rectangle())
        .gesture(
            DragGesture(minimumDistance: 1)
                .onChanged { value in
                    onDrag(value.translation.width)
                }
                .onEnded { _ in
                    onDragEnd()
                }
        )
        .onHover { hovering in
            if hovering {
                NSCursor.resizeLeftRight.push()
            } else {
                NSCursor.pop()
            }
        }
    }
}
