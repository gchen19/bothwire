# Bothwire — Mac App Store Approval Guidance

## Current State Assessment

Bothwire in its current form **cannot be submitted to the Mac App Store**. The three core features — serial port access, SSH, and local shell — use APIs and patterns that violate App Store sandbox requirements.

This document covers what needs to change and outlines two distribution strategies.

---

## Critical Blockers (Automatic Rejection)

### 1. App Sandbox is Disabled

- `Binate.entitlements` is empty — no sandbox enabled.
- **Mac App Store requires all apps to be sandboxed.** No exceptions.

### 2. Direct `/dev/*` Serial Port Access

- `SerialConnection.swift:115` — calls POSIX `open()` on `/dev/cu.*` paths.
- `SerialPortManager.swift:25` — scans `/dev` directory contents.
- Sandboxed apps **cannot access `/dev/` device files** through POSIX file I/O alone.

### 3. Process Spawning (SSH & Shell)

- `Session.swift:52` — hardcodes `/usr/bin/ssh`.
- `TerminalWrapper.swift:40` — calls `startProcess()` (fork/exec under the hood).
- `SSHKeyManager.swift:81,153` — spawns `/usr/bin/ssh-keygen`.
- Sandboxed apps **cannot fork arbitrary child processes** or execute system binaries.

### 4. IOKit Private Framework Usage

- `SerialPortManager.swift:3-4` — imports `IOKit` and `IOKit.serial`.
- Uses `IOServiceMatching`, `IOIteratorNext`, `IORegistryEntryCreateCFProperty`.
- IOKit *is* usable in sandbox for USB device discovery (see below), but the current usage pattern (scanning `/dev/` paths from IOKit results) needs reworking.

### 5. Hardened Runtime Not Enabled

- `project.yml` has no hardened runtime configuration.
- **Required** for both notarization and App Store submission.

### 6. Missing Privacy Manifest & Info.plist Entries

- No `NSLocalNetworkUsageDescription` (needed for network operations).
- No Apple Privacy Manifest (`PrivacyInfo.xcprivacy`) — required since 2024 for all App Store submissions.

---

## Medium Issues (Fixable with Entitlements)

| Issue | File | Fix |
|-------|------|-----|
| File logging to arbitrary paths | `SessionLogger.swift` | Add `com.apple.security.files.user-selected.read-write`, use `NSOpenPanel`/`NSSavePanel` |
| XMODEM file receive | `XmodemTransfer.swift` | Same — use file dialogs for user-selected locations |
| Application Support storage | `Macro.swift`, `DecoderStore.swift`, `ConnectionProfile.swift` | Already in `~/Library/Application Support/` — works with sandbox container automatically |
| `~/.ssh` directory access | `SSHKeyManager.swift` | Needs redesign — see SSH section below |

---

## How Serial by Decisive Tactics Solved This

[Serial](https://apps.apple.com/us/app/serial/id877615577?mt=12) ($40, on App Store since 2014) is the closest comparable app. Their approach:

### User-Space USB Drivers

Serial does **not** use `open("/dev/cu.*")` for USB devices. Instead, they communicate **directly with USB hardware** using IOKit's user-space USB APIs — bypassing kernel drivers entirely.

| Approach | Bothwire (current) | Serial by Decisive Tactics |
|----------|-------------------|---------------------------|
| USB-serial adapter | Kernel driver creates `/dev/cu.*` → app opens that file | App talks **directly to USB endpoints** via IOKit |
| FTDI/Prolific/CH34x | Requires third-party kext or DriverKit driver | **Built-in** — app contains its own protocol implementation per chip |
| Sandbox compatible | No | Yes — USB device access allowed with entitlement |

### Entitlements Used

1. **`com.apple.security.device.usb`** — discover and communicate with USB devices via IOKit user-space APIs (FTDI, Prolific, CH34x, SiLabs, TI chips).
2. **`com.apple.security.device.serial`** — access `/dev/cu.*` paths in the sandbox for devices with existing system drivers (Bluetooth SPP, etc.).

### Scope Limitation

Serial is **purely** a serial terminal. No SSH, no local shell, no process spawning. This narrow scope fits cleanly in the sandbox.

### Engineering Effort

Decisive Tactics implemented USB protocol stacks for each chip family:

- **CDC ACM** — standard USB serial class (simplest)
- **FTDI** — vendor-specific USB commands for baud rate, flow control, bulk data transfer
- **Prolific PL2303** — proprietary USB protocol
- **CH34x (CH340/CH341)** — WCH's proprietary protocol
- **SiLabs CP210x** — Silicon Labs USB-serial protocol
- **TI** — Texas Instruments bridge chips
- **Keyspan** — legacy adapters
- **FTDI FT260 / SiLabs CP2110** — HID-based USB-serial bridges

Each chip family has its own vendor-specific USB command set. This is a significant engineering effort (likely months of development) and the core reason the app costs $40.

---

## Distribution Strategy A: Direct Distribution (Recommended)

This is what iTerm2, CoolTerm, minicom, and most terminal apps do. **No sandbox required.** All current Bothwire features work as-is.

### Requirements

1. **Apple Developer Account** — $99/year at [developer.apple.com](https://developer.apple.com/programs/)
2. **Developer ID signing** — code sign with "Developer ID Application" certificate
3. **Hardened Runtime** — must be enabled
4. **Notarization** — submit to Apple's notarization service (~minutes, automated)

### Implementation Steps

#### Step 1: Configure Signing in `project.yml`

```yaml
settings:
  base:
    CODE_SIGN_IDENTITY: "Developer ID Application"
    DEVELOPMENT_TEAM: YOUR_TEAM_ID
    CODE_SIGN_STYLE: Manual
    ENABLE_HARDENED_RUNTIME: YES
```

#### Step 2: Add Hardened Runtime Entitlements

Update `Binate.entitlements`:

```xml
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN"
  "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>com.apple.security.cs.allow-unsigned-executable-memory</key>
    <true/>
    <key>com.apple.security.cs.disable-library-validation</key>
    <true/>
    <key>com.apple.security.network.client</key>
    <true/>
    <key>com.apple.security.files.user-selected.read-write</key>
    <true/>
</dict>
</plist>
```

Start minimal — add entitlements only as needed when the hardened runtime blocks functionality.

#### Step 3: Build, Sign, and Notarize

```bash
# Build release archive
xcodebuild archive -project Binate.xcodeproj -scheme Binate \
  -archivePath build/Binate.xcarchive

# Export signed app
xcodebuild -exportArchive -archivePath build/Binate.xcarchive \
  -exportOptionsPlist ExportOptions.plist \
  -exportPath build/

# Notarize
xcrun notarytool submit build/Binate.app.zip \
  --apple-id you@email.com \
  --team-id YOUR_TEAM_ID \
  --password @keychain:AC_PASSWORD \
  --wait

# Staple the notarization ticket
xcrun stapler staple build/Binate.app
```

#### Step 4: Create DMG for Distribution

```bash
hdiutil create -volname Binate -srcfolder build/Binate.app \
  -ov -format UDZO Binate.dmg

# Notarize the DMG too
xcrun notarytool submit Binate.dmg \
  --apple-id you@email.com \
  --team-id YOUR_TEAM_ID \
  --password @keychain:AC_PASSWORD \
  --wait

xcrun stapler staple Binate.dmg
```

#### Step 5: Distribute

- GitHub Releases
- Project website
- Homebrew Cask (`brew install --cask bothwire`)

Users can download and open without Gatekeeper warnings thanks to notarization.

### Estimated Effort

**1-2 days.** No code changes required — only build configuration, signing, and notarization.

### Monetization for Direct Distribution

Since there's no App Store handling payments, you need your own payment and licensing solution.

#### Payment Processors

| Provider | Used By | Fee | What It Handles |
|----------|---------|-----|-----------------|
| **[Paddle](https://www.paddle.com/)** | Sketch, Nova (Panic), Proxyman | ~5-10% | Payments, license keys, tax/VAT compliance worldwide, refunds. Has a macOS SDK for in-app license activation. **Most popular choice for indie Mac apps.** |
| **[Lemon Squeezy](https://www.lemonsqueezy.com/)** | Growing indie adoption | ~5-10% | Checkout pages, license keys, global tax compliance. Acquired by Stripe. |
| **[FastSpring](https://www.fastspring.com/)** | BBEdit, previously Affinity | ~5-8% | Established reseller for desktop software. Handles merchant-of-record responsibilities. |
| **[Gumroad](https://gumroad.com/)** | Simpler products | 10% | Simple checkout page. You handle license key validation yourself. |
| **[Stripe](https://stripe.com/) (self-hosted)** | Advanced/custom setups | ~2.9% + $0.30 | Lowest fees but you build everything: checkout page, license key infrastructure, tax compliance, refunds. |

**Recommended: Paddle** — it's the de facto standard for paid Mac apps outside the App Store.

#### License Key Flow

1. User visits your website → clicks "Buy" → Paddle/Lemon Squeezy checkout
2. Processor charges the card, emails a **license key** to the user
3. User opens Bothwire → enters license key in a registration dialog
4. App validates the key (offline cryptographic signature check or online activation ping)
5. App unlocks / removes trial limitations

#### What Paddle Provides (as an example)

- Hosted checkout — no need to build a payment page
- License key generation and management dashboard
- **macOS SDK** — drop-in framework for activation/deactivation/trial management
- Trial period support (e.g., 14-day free trial, then requires purchase)
- Automatic tax/VAT handling for 200+ countries (this is the hard part to DIY)
- Software update framework integration
- Analytics on sales, trials, conversions

#### Auto-Updates

Outside the App Store, there's no automatic update mechanism. Use **[Sparkle](https://sparkle-project.org/)** — the standard open-source macOS framework for self-updating apps.

- Drop-in framework, widely trusted (used by Firefox, VLC, Signal, etc.)
- Hosts an appcast XML feed on your server or GitHub
- Shows update-available dialogs, downloads and installs in-place
- Supports delta updates for smaller downloads
- Code-signed update verification for security

#### Alternative Monetization Models

| Model | How It Works | Examples |
|-------|-------------|----------|
| **Paid upfront** | One-time purchase, free updates for life or a major version | CoolTerm, Serial ($40) |
| **Paid with major version upgrades** | Free minor updates, charge again for v2, v3, etc. | Sketch, BBEdit |
| **Free + donations** | Open source, accept GitHub Sponsors or Ko-fi | iTerm2, Alacritty |
| **Freemium** | Core features free, charge for pro features (e.g., protocol decoders, XMODEM, macros) | Many dev tools |
| **Free personal / paid commercial** | Dual license | Qt, JetBrains (community/pro) |

#### Fee Comparison: App Store vs Direct

| | App Store | Direct (Paddle) |
|--|-----------|-----------------|
| Platform cut | 30% (15% under Small Business Program) | 0% |
| Payment processing | Included in the 30% | ~5-10% (Paddle) |
| Tax/VAT compliance | Apple handles it | Paddle handles it |
| Refunds | Apple handles it | Paddle handles it |
| License key system | Not needed (receipt validation) | Paddle SDK or custom |
| Auto-updates | App Store handles it | Sparkle framework |
| Discoverability | App Store search | SEO, Homebrew, word of mouth |

**Net revenue comparison on a $30 sale:**
- App Store: $21.00 (after 30%) or $25.50 (after 15% small business)
- Paddle: ~$27.00 (after ~10%)

---

## Distribution Strategy B: Mac App Store

### Required Entitlements

```xml
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN"
  "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>com.apple.security.app-sandbox</key>
    <true/>
    <key>com.apple.security.device.usb</key>
    <true/>
    <key>com.apple.security.device.serial</key>
    <true/>
    <key>com.apple.security.network.client</key>
    <true/>
    <key>com.apple.security.files.user-selected.read-write</key>
    <true/>
</dict>
</plist>
```

### Phase 1: Sandbox + File Access (2-3 days)

- Enable sandbox in entitlements.
- Audit all file operations — ensure logging, XMODEM receive, and JSON plugin import use `NSOpenPanel`/`NSSavePanel` for user-selected paths.
- Ensure Application Support storage works within sandbox container.
- Add `PrivacyInfo.xcprivacy` privacy manifest.
- Update `Info.plist` with required descriptions.

### Phase 2: Serial Port — Minimum Viable (2-4 weeks)

Rewrite `SerialConnection` and `SerialPortManager` to use two strategies:

**Strategy A — `com.apple.security.device.serial` entitlement:**
- Keep the current POSIX `open()` approach for `/dev/cu.*` paths.
- This entitlement may allow it to work in sandbox for devices that already have system-level drivers.
- Test this first — it's the least amount of work if it covers enough devices.

**Strategy B — User-space USB drivers via IOKit:**
- Use IOKit user-space USB APIs to talk directly to USB endpoints.
- At minimum, implement **CDC ACM** (the USB serial class standard) — this covers Arduino, many ESP32 boards, and modern USB-serial adapters.
- Optionally implement **CH34x** and **FTDI** protocols for broader adapter coverage.
- Reference materials:
  - [USBSerialDriverKit documentation](https://developer.apple.com/documentation/usbserialdriverkit)
  - USB CDC ACM specification (public, relatively simple)
  - CH340/CH341 datasheets (available from WCH)
  - FTDI application notes (available from ftdichip.com)

**Device discovery:**
- Use `IOServiceMatching` + `IOServiceAddMatchingNotification` to detect USB serial devices.
- This is already partially implemented in `SerialPortManager.swift` — adapt it to also open USB device interfaces directly rather than just reading `/dev/` paths.

### Phase 3: SSH Replacement (1-2 weeks)

Replace `/usr/bin/ssh` process spawning with an embedded SSH library:

| Option | Pros | Cons |
|--------|------|------|
| [SwiftNIO SSH](https://github.com/apple/swift-nio-ssh) | Pure Swift, Apple-maintained, active development | Lower-level API, need to build terminal integration |
| [libssh2](https://www.libssh2.org/) via C bridge | Mature, well-tested, widely used | C library, needs bridging header |
| [Shout](https://github.com/jakeheis/Shout) | Swift wrapper around libssh2 | Less maintained |

Recommended: **SwiftNIO SSH** — it's Apple's own library and most likely to stay compatible with App Store requirements long-term.

### Phase 4: SSH Key Management Replacement (2-3 days)

Replace `SSHKeyManager.swift` process spawning of `/usr/bin/ssh-keygen`:

- Use **Swift Crypto** or **CryptoKit** for Ed25519/RSA key generation in-process.
- Store keys in the app's sandbox container or use `NSOpenPanel` for import/export.
- Remove direct `~/.ssh` directory access.

### Phase 5: Remove Local Shell (1 day)

Local shell sessions (fork/exec of user's shell) cannot work in the sandbox. Options:

- **Remove the feature** from the App Store version.
- **Replace with a built-in command set** (limited utility).
- Ship two versions: App Store (serial + SSH only) and direct download (full features).

### Phase 6: App Store Submission (1-2 days)

- Screenshots (minimum 1280x800).
- App description, categories (Developer Tools or Utilities), age rating.
- App Review notes explaining serial port access use case.
- Pricing decision.

### Estimated Total Effort

| Phase | Work | Time |
|-------|------|------|
| 1. Sandbox + file access | Entitlements, file dialogs, privacy manifest | 2-3 days |
| 2. Serial port rewrite | User-space USB drivers (CDC ACM minimum) | 2-4 weeks |
| 3. SSH replacement | Embed SwiftNIO SSH or libssh2 | 1-2 weeks |
| 4. SSH key gen replacement | Swift Crypto for key generation | 2-3 days |
| 5. Remove local shell | Feature removal or replacement | 1 day |
| 6. App Store submission | Metadata, screenshots, review | 1-2 days |
| **Total** | | **5-9 weeks** |

---

## Freemium Model

### Philosophy

The free tier should be the **best free serial terminal on macOS** — better than `screen`, `minicom`, CoolTerm, or any other free option. Users should genuinely love the free version. Once they're hooked, Pro unlocks styling customization and power-user features.

**The principle:** Free gets the job done. Pro makes it yours and makes you faster.

### Tier Split

#### Free Tier — "Bothwire"

A complete, polished serial terminal that beats every free alternative:

**Connections:**
- Serial connection (all baud rates, data bits, stop bits, parity, flow control)
- SSH connection
- Local shell sessions
- Multi-session sidebar (create, close, switch)

**Terminal:**
- VT100/ANSI terminal emulation (via SwiftTerm)
- Find in scrollback (Cmd+F)
- Send break signal (Cmd+B)
- Line ending configuration (CR/LF/CRLF)
- Local echo toggle

**Serial features:**
- TX/RX byte counters in status bar
- Modem signal LEDs (CTS/DSR/DCD)
- DTR/RTS signal control
- Auto-reconnect on disconnect

**Appearance (default only):**
- Single default theme (e.g., dark terminal)
- Default monospace font at default size
- Functional but not customizable

**Why this wins over free alternatives:**
- `screen` / `minicom` — no GUI, cryptic key bindings, no multi-session
- CoolTerm — dated UI, no SSH, no VT100 emulation
- PuTTY (via Wine/ports) — not native, clunky on macOS
- Bothwire free tier — native SwiftUI, modern sidebar, serial + SSH + shell, just works

#### Pro Tier — "Bothwire Pro"

Customization and power features for daily users:

| Category | Features | Why it's worth paying for |
|----------|----------|--------------------------|
| **Appearance** | Custom themes, font picker (family + size), custom colors (background, text, cursor, selection), multiple built-in theme presets | Make it yours — match your IDE, reduce eye strain |
| **Hex view** | Hex display pane (raw bytes alongside ASCII) | Essential for embedded/binary protocol debugging |
| **Protocol decoders** | AT command, NMEA 0183, binary frame, JSON plugin, future Modbus | Deep packet inspection without Wireshark |
| **File transfer** | Plain text send (line-by-line), XMODEM send/receive with progress | Flash firmware, upload configs, download logs |
| **Macros** | Create/edit/run command sequences with delays, Cmd+1-9 shortcuts, import/export | Automate repetitive test sequences |
| **Session logging** | Raw text + timestamped log files | Capture test sessions, debug later |
| **Connection profiles** | Save/load named configurations | One-click connect to your bench devices |
| **SSH key management** | Scan, generate, import, delete keys | Manage keys without touching the terminal |
| **Decoder settings** | Per-session decoder enable/disable, ANSI injection toggle, frame format editor | Fine-tune decoder behavior per device |

### Pricing

| Model | Price | Rationale |
|-------|-------|-----------|
| **One-time purchase** | **$24.99** | Simple, engineers prefer it, competitive with Serial ($40). No subscription fatigue. |
| Paid major version upgrades | $14.99–$19.99 for v2, v3 | Funds continued development. Existing users get a discount. |

### What Free Users See

Pro features are **visible but locked** — not hidden. This is critical for conversion:

- Toolbar shows hex, decoder, macro, logging, XMODEM buttons — but they're dimmed with a small lock icon
- Clicking a locked button shows an inline upgrade prompt (not a popup)
- Settings shows the Appearance tab with theme/font options grayed out and a "Pro" badge
- The decoder pane slot shows a tasteful "Unlock Protocol Decoders with Bothwire Pro" placeholder
- Connection profiles section in the sidebar shows "Save this connection" with a Pro badge

The free experience never feels broken or nagging — it's a complete tool. The Pro features are just visibly available when they want more.

### Technical Implementation

#### 1. License Manager (`LicenseManager.swift`)

A singleton that gates feature access:

```swift
import Foundation

enum LicenseTier: String, Codable {
    case free
    case pro
}

@Observable
final class LicenseManager {
    static let shared = LicenseManager()

    private(set) var tier: LicenseTier = .free
    private(set) var licenseKey: String?

    var isPro: Bool { tier == .pro }

    /// Pro features available if licensed OR in trial period
    var proFeaturesAvailable: Bool { isPro || isInTrial }

    // --- Trial ---

    private static let trialDays = 14
    private var firstLaunchDate: Date?

    var isInTrial: Bool {
        guard tier == .free else { return false }
        guard let firstLaunch = firstLaunchDate else {
            firstLaunchDate = Date()
            saveToDisk()
            return true
        }
        return Date().timeIntervalSince(firstLaunch) < Double(Self.trialDays * 86400)
    }

    var trialDaysRemaining: Int {
        guard let firstLaunch = firstLaunchDate else { return Self.trialDays }
        let elapsed = Date().timeIntervalSince(firstLaunch) / 86400
        return max(0, Self.trialDays - Int(elapsed))
    }

    // --- Activation ---

    func activate(key: String) -> Bool {
        // Validate with Paddle SDK or offline signature check
        tier = .pro
        licenseKey = key
        saveToDisk()
        return true
    }

    func deactivate() {
        tier = .free
        licenseKey = nil
        saveToDisk()
    }

    private func saveToDisk() { /* persist to Application Support */ }
    private func loadFromDisk() { /* load on init */ }
}
```

#### 2. Feature Gating Pattern

Gate at the **view layer** — show locked, don't hide:

```swift
// Toolbar buttons: visible but locked
ToolbarButton(icon: "hexagon", label: "Hex View") { showHex.toggle() }
    .proGated()  // custom modifier

// Pane content: placeholder when locked
if LicenseManager.shared.proFeaturesAvailable {
    DecoderView(engine: decoderEngine)
} else {
    ProUpgradePrompt(feature: "Protocol Decoders")
}

// Settings: show options but disable editing
FontPicker(selection: $font)
    .disabled(!LicenseManager.shared.proFeaturesAvailable)
    .overlay { if !LicenseManager.shared.proFeaturesAvailable { ProBadge() } }
```

#### 3. Pro Upgrade Prompt View

Shown inline where locked features would appear — tasteful, not aggressive:

```swift
struct ProUpgradePrompt: View {
    let feature: String

    var body: some View {
        VStack(spacing: 12) {
            Image(systemName: "sparkles")
                .font(.largeTitle)
                .foregroundStyle(.tint)
            Text("Unlock \(feature)")
                .font(.headline)
            Text("Part of Bothwire Pro — includes themes, decoders, macros, file transfer, logging, and more.")
                .font(.caption)
                .foregroundStyle(.secondary)
                .multilineTextAlignment(.center)
            Button("Upgrade to Pro") {
                LicenseManager.shared.showUpgradeSheet()
            }
            .buttonStyle(.borderedProminent)
        }
        .padding(24)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}
```

#### 4. Where to Gate (File-by-File)

| File | What to Gate | Gating Style |
|------|-------------|--------------|
| `SessionContainerView.swift` | Hex view, decoder, logging, macro, XMODEM toolbar buttons | Dimmed + lock icon overlay |
| `ProcessSessionContainerView.swift` | Macro button, logging button | Dimmed + lock icon overlay |
| `DecoderView.swift` | Entire decoder pane | Replace with ProUpgradePrompt |
| `DecoderSettingsView.swift` | Decoder enable/disable popover | Gate the popover trigger |
| `MacroListView.swift` | Macro list popover | Replace with ProUpgradePrompt |
| `XmodemProgressView.swift` | XMODEM send/receive menu items | Gate menu items, show prompt on tap |
| `ConnectionSheet.swift` | "Save as Profile" action | Show Pro badge, prompt on tap |
| `SettingsView.swift` | Appearance tab (themes, fonts, colors), SSH keys tab, decoders tab | Show controls disabled with Pro badge |

#### 5. Integration with Payment Provider

**With Paddle (direct distribution):**

```swift
import Paddle

let paddle = Paddle.sharedInstance(
    withVendorID: "YOUR_VENDOR_ID",
    apiKey: "YOUR_API_KEY",
    productID: "YOUR_PRODUCT_ID"
)

// Show purchase/activation dialog:
paddle.showProductAccessDialog()

// Check on launch:
if paddle.activated() {
    LicenseManager.shared.tier = .pro
}
```

**With StoreKit 2 (App Store version):**

```swift
import StoreKit

let proProductID = "com.bothwire.pro"

// Purchase:
if let product = try await Product.products(for: [proProductID]).first {
    let result = try await product.purchase()
    // Handle result, update LicenseManager
}

// Check entitlements on launch:
for await result in Transaction.currentEntitlements {
    if case .verified(let tx) = result, tx.productID == proProductID {
        LicenseManager.shared.tier = .pro
    }
}
```

The `LicenseManager` abstraction keeps all view-level gating identical — only the activation backend changes between Paddle and StoreKit.

#### 6. Trial Period

On first launch, all Pro features are unlocked for **14 days**. This lets users experience the full app before deciding. After the trial:

- Pro features lock to their gated state (visible, dimmed, upgrade prompt)
- A subtle banner appears: "Your Pro trial has ended — [Upgrade to keep all features]"
- The free tier remains fully functional — nothing breaks, no nag screens

### Implementation Effort

| Step | Work | Time |
|------|------|------|
| Create `LicenseManager.swift` | Singleton, persistence, tier logic, trial timer | 1 day |
| Create `ProUpgradePrompt` + `ProBadge` views | Reusable gating UI components | 0.5 day |
| Gate existing views | Add checks to ~8 view files (see table above) | 1-2 days |
| Move appearance settings behind gate | Default theme for free, full customization for Pro | 0.5 day |
| Integrate payment SDK | Paddle SDK or StoreKit 2 | 1-2 days |
| Activation/registration UI | License key entry sheet, "Manage License" in settings | 1 day |
| Testing | Verify free/pro/trial states across all gated features | 1 day |
| **Total** | | **6-8 days** |

---

## Hybrid Strategy (Recommended if App Store is a Goal)

Ship **two distributions**:

1. **Direct download** (Developer ID + notarization) — full features, no sandbox. Ship immediately with 1-2 days of work.
2. **App Store version** — serial + SSH only, sandboxed. Develop over 5-9 weeks as a parallel effort.

This gets Bothwire into users' hands quickly while working toward App Store presence for discoverability and trust.

---

## Reference Links

- [Configuring the macOS App Sandbox — Apple Developer](https://developer.apple.com/documentation/xcode/configuring-the-macos-app-sandbox)
- [App Sandbox Entitlements Reference — Apple Developer (Archive)](https://developer.apple.com/library/archive/documentation/Miscellaneous/Reference/EntitlementKeyReference/Chapters/EnablingAppSandbox.html)
- [com.apple.security.device.usb — Apple Developer](https://developer.apple.com/documentation/bundleresources/entitlements/com.apple.security.device.usb)
- [SerialDriverKit — Apple Developer](https://developer.apple.com/documentation/serialdriverkit)
- [USBSerialDriverKit — Apple Developer](https://developer.apple.com/documentation/usbserialdriverkit)
- [DriverKit — Apple Developer](https://developer.apple.com/documentation/driverkit)
- [SwiftNIO SSH — GitHub](https://github.com/apple/swift-nio-ssh)
- [Serial by Decisive Tactics](https://www.decisivetactics.com/products/serial/)
- [rdar://9993340: App Sandbox and Serial Ports](https://openradar.appspot.com/9993340)
