import Foundation
#if canImport(Combine)
import Combine
#endif

/// Information about an SSH key found in ~/.ssh/
struct SSHKeyInfo: Identifiable, Hashable {
    let id = UUID()
    let path: String
    let filename: String
    let type: String       // e.g., "RSA", "ED25519", "ECDSA"
    let bits: String       // e.g., "256", "3072", "4096"
    let fingerprint: String
}

/// Manages SSH keys in ~/.ssh/ — scanning, generating, importing, and deleting.
class SSHKeyManager: ObservableObject {
    @Published var keys: [SSHKeyInfo] = []

    private var sshDir: String {
        NSHomeDirectory() + "/.ssh"
    }

    init() {
        refresh()
    }

    /// Scans ~/.ssh/ for private keys and reads their metadata via ssh-keygen.
    func refresh() {
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            guard let self else { return }
            let fm = FileManager.default
            let sshPath = self.sshDir

            guard let entries = try? fm.contentsOfDirectory(atPath: sshPath) else {
                DispatchQueue.main.async { self.keys = [] }
                return
            }

            // Private keys: files that don't end in .pub, .known_hosts, config, etc.
            let skipSuffixes = [".pub", ".known_hosts", ".known_hosts.old", ".config"]
            let skipNames = Set(["config", "known_hosts", "known_hosts.old", "authorized_keys", "environment"])

            let candidates = entries.filter { name in
                if skipNames.contains(name) { return false }
                if skipSuffixes.contains(where: { name.hasSuffix($0) }) { return false }
                // Check if it's a regular file (not directory)
                var isDir: ObjCBool = false
                let fullPath = (sshPath as NSString).appendingPathComponent(name)
                fm.fileExists(atPath: fullPath, isDirectory: &isDir)
                return !isDir.boolValue
            }

            var discovered: [SSHKeyInfo] = []
            for name in candidates {
                let fullPath = (sshPath as NSString).appendingPathComponent(name)
                if let info = self.keyInfo(at: fullPath, filename: name) {
                    discovered.append(info)
                }
            }

            discovered.sort { $0.filename < $1.filename }
            DispatchQueue.main.async { self.keys = discovered }
        }
    }

    /// Generates a new SSH key pair using ssh-keygen.
    func generateKey(type: String, filename: String, comment: String, passphrase: String) throws {
        let keyPath = (sshDir as NSString).appendingPathComponent(filename)

        // Ensure ~/.ssh exists
        let fm = FileManager.default
        if !fm.fileExists(atPath: sshDir) {
            try fm.createDirectory(atPath: sshDir, withIntermediateDirectories: true)
            // Set permissions 700
            try fm.setAttributes([.posixPermissions: 0o700], ofItemAtPath: sshDir)
        }

        // Don't overwrite existing keys
        guard !fm.fileExists(atPath: keyPath) else {
            throw SSHKeyError.keyAlreadyExists(filename)
        }

        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/usr/bin/ssh-keygen")
        process.arguments = [
            "-t", type.lowercased(),
            "-f", keyPath,
            "-C", comment.isEmpty ? "\(NSUserName())@\(Host.current().localizedName ?? "mac")" : comment,
            "-N", passphrase
        ]

        // Add bits for RSA
        if type.lowercased() == "rsa" {
            process.arguments?.insert(contentsOf: ["-b", "4096"], at: 1)
        }

        let pipe = Pipe()
        process.standardOutput = pipe
        process.standardError = pipe

        try process.run()
        process.waitUntilExit()

        guard process.terminationStatus == 0 else {
            let output = String(data: pipe.fileHandleForReading.readDataToEndOfFile(), encoding: .utf8) ?? ""
            throw SSHKeyError.generationFailed(output)
        }

        refresh()
    }

    /// Imports an SSH key file by copying it to ~/.ssh/ and setting permissions.
    func importKey(from url: URL) throws {
        let fm = FileManager.default

        // Ensure ~/.ssh exists
        if !fm.fileExists(atPath: sshDir) {
            try fm.createDirectory(atPath: sshDir, withIntermediateDirectories: true)
            try fm.setAttributes([.posixPermissions: 0o700], ofItemAtPath: sshDir)
        }

        let destPath = (sshDir as NSString).appendingPathComponent(url.lastPathComponent)
        guard !fm.fileExists(atPath: destPath) else {
            throw SSHKeyError.keyAlreadyExists(url.lastPathComponent)
        }

        #if os(macOS)
        _ = url.startAccessingSecurityScopedResource()
        defer { url.stopAccessingSecurityScopedResource() }
        #endif

        try fm.copyItem(atPath: url.path, toPath: destPath)
        try fm.setAttributes([.posixPermissions: 0o600], ofItemAtPath: destPath)

        // Also copy .pub if it exists
        let pubPath = url.path + ".pub"
        let destPubPath = destPath + ".pub"
        if fm.fileExists(atPath: pubPath) {
            try fm.copyItem(atPath: pubPath, toPath: destPubPath)
            try fm.setAttributes([.posixPermissions: 0o644], ofItemAtPath: destPubPath)
        }

        refresh()
    }

    /// Deletes a key (both private and .pub).
    func deleteKey(_ key: SSHKeyInfo) {
        let fm = FileManager.default
        try? fm.removeItem(atPath: key.path)
        try? fm.removeItem(atPath: key.path + ".pub")
        refresh()
    }

    // MARK: - Private

    private func keyInfo(at path: String, filename: String) -> SSHKeyInfo? {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/usr/bin/ssh-keygen")
        process.arguments = ["-l", "-f", path]

        let pipe = Pipe()
        process.standardOutput = pipe
        process.standardError = Pipe()

        do {
            try process.run()
            process.waitUntilExit()
        } catch {
            return nil
        }

        guard process.terminationStatus == 0 else { return nil }

        let output = String(data: pipe.fileHandleForReading.readDataToEndOfFile(), encoding: .utf8) ?? ""
        // Format: "4096 SHA256:xxxx... comment (RSA)"
        let parts = output.trimmingCharacters(in: .whitespacesAndNewlines).components(separatedBy: " ")
        guard parts.count >= 4 else { return nil }

        let bits = parts[0]
        let fingerprint = parts[1]
        // Type is in parens at end, e.g., "(RSA)"
        let typePart = parts.last ?? ""
        let keyType = typePart.trimmingCharacters(in: CharacterSet(charactersIn: "()"))

        return SSHKeyInfo(
            path: path,
            filename: filename,
            type: keyType,
            bits: bits,
            fingerprint: fingerprint
        )
    }
}

enum SSHKeyError: LocalizedError {
    case keyAlreadyExists(String)
    case generationFailed(String)

    var errorDescription: String? {
        switch self {
        case .keyAlreadyExists(let name):
            return "A key named '\(name)' already exists in ~/.ssh/"
        case .generationFailed(let output):
            return "Key generation failed: \(output)"
        }
    }
}
