import SwiftUI
import Security

struct Machine: Codable, Identifiable {
    let id: String
    let name: String
    let record: String
    init(_ record: String) throws {
        struct Identity: Decodable { let id: String; let name: String }
        let info = try JSONDecoder().decode(Identity.self, from: Data(record.utf8))
        id = info.id
        name = info.name
        self.record = record
    }
}

enum Computers {
    static let url = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        .appendingPathComponent("computers.json")

    static func save(_ machines: [Machine]) throws {
        try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        try JSONEncoder().encode(machines).write(to: url, options: .atomic)
    }
    static func load() -> [Machine] {
        (try? JSONDecoder().decode([Machine].self, from: Data(contentsOf: url))) ?? []
    }
    static func invitation(_ code: String) async throws -> String {
        guard code.range(of: "^[0-9]{6}$", options: .regularExpression) != nil,
              let url = URL(string: "https://writan-join.floral-bird-5f7a.workers.dev/rooms/" + code) else {
            throw Failure.Rejected(message: "Enter the six digits from Writan.")
        }
        let (bytes, response) = try await URLSession.shared.data(for: URLRequest(url: url, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: 8))
        guard (response as? HTTPURLResponse)?.statusCode == 200,
              let json = try JSONSerialization.jsonObject(with: bytes) as? [String: Any],
              let address = json["endpointAddr"] as? [String: Any] else {
            throw Failure.Rejected(message: "That code is unavailable. Ask for a new code.")
        }
        return String(decoding: try JSONSerialization.data(withJSONObject: address), as: UTF8.self)
    }
}

func userMessage(_ error: Error) -> String {
    if let failure = error as? Failure, case .Rejected(let message) = failure { return message }
    return error.localizedDescription
}

struct ConnectSheet: View {
    @ObservedObject var model: Workspace
    let joining: Bool
    @State private var code = ""
    @State private var busy = false
    @State private var failure = ""
    @State private var attempt: Task<Void, Never>?
    @FocusState private var focused: Bool
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(spacing: 16) {
                    Image(systemName: joining ? "person.2" : "laptopcomputer")
                        .font(.system(size: 34)).foregroundStyle(model.accent)
                    Text(joining ? "Enter a code" : "Enter a pairing code").font(.title2.bold())
                    Text(joining ? "Ask the person sharing the document for their six-digit code." :
                            "On your computer, open Writan Settings → Other computers → Add a computer.")
                        .font(.subheadline).foregroundStyle(.secondary).multilineTextAlignment(.center)
                    if joining {
                        TextField("Your name", text: $model.name).textContentType(.name)
                            .padding(.horizontal, 14).frame(minHeight: 48)
                            .background(Color(uiColor: .secondarySystemBackground), in: RoundedRectangle(cornerRadius: 14))
                    }
                    HStack(spacing: 7) {
                        ForEach(0..<6, id: \.self) { i in
                            RoundedRectangle(cornerRadius: 12)
                                .fill(Color(uiColor: .secondarySystemBackground))
                                .aspectRatio(0.8, contentMode: .fit)
                                .overlay(Text(String(code.dropFirst(i).prefix(1))).font(.title2.monospacedDigit()))
                                .overlay(RoundedRectangle(cornerRadius: 12).stroke(focused && i == code.count ? model.accent : .clear, lineWidth: 1.5))
                        }
                    }.accessibilityHidden(true)
                    .overlay {
                        TextField("", text: $code)
                            .foregroundStyle(.clear).tint(.clear).focused($focused)
                            .textContentType(.oneTimeCode).keyboardType(.numberPad)
                            .accessibilityLabel(joining ? "Six-digit code" : "Pairing code")
                            .onChange(of: code) { code = String($0.filter { $0.isASCII && $0.isNumber }.prefix(6)) }
                    }.contentShape(Rectangle()).onTapGesture { focused = true }
                    if busy || model.joining {
                        ProgressView(joining ? "Waiting for the host…" : "Approve this phone on your computer.")
                    } else {
                        Button(action: connect) {
                            Text(joining ? "Ask to join" : "Pair").font(.headline)
                                .frame(maxWidth: .infinity, minHeight: 50)
                                .foregroundStyle(.white).background(model.accent, in: Capsule())
                        }.disabled(!valid).opacity(valid ? 1 : 0.45)
                    }
                    if !failure.isEmpty || !model.joinError.isEmpty {
                        Text(failure.isEmpty ? model.joinError : failure).foregroundStyle(.red).font(.subheadline)
                    }
                }.frame(maxWidth: 304).padding(.horizontal, 28).padding(.top, 32).frame(maxWidth: .infinity)
            }.navigationTitle(joining ? "Join a document" : "Pair a computer").navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } } }
        }
        .presentationDetents([.height(joining ? 510 : 450), .large])
        .onAppear {
            if joining { code = model.scannedCode; model.scannedCode = "" }
        }
        .onDisappear {
            attempt?.cancel()
            if model.joining { model.send("cancelJoin"); model.joining = false }
            model.joinError = ""
        }
    }
    private var valid: Bool { code.count == 6 && (!joining || !model.name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty) }

    private func connect() {
        focused = false
        failure = ""
        if joining {
            model.joining = true
            model.send("joinCode", [code, model.name])
            return
        }
        busy = true
        attempt = Task {
            defer { busy = false }
            do {
                let entry = try await Computers.invitation(code)
                try Task.checkCancellation()
                let pending = try await pair(key: pairingKey(), entry: entry, name: model.name.isEmpty ? "Writan on iPhone" : model.name)
                let machine = try Machine(pending.record())
                let updated = model.machines.filter { $0.id != machine.id } + [machine]
                do {
                    try Task.checkCancellation()
                    try Computers.save(updated)
                } catch { try? await pending.confirm(saved: false); throw error }
                model.machines = updated
                try await pending.confirm(saved: true)
                if !Task.isCancelled { model.page = "Browse"; model.panel = nil }
            } catch { failure = userMessage(error) }
        }
    }
}

// Resolve just the shared roots when Browse is on screen. Use the same session
// for the selected folder, and release it when leaving Browse.
struct ComputerLocations: View {
    @ObservedObject var model: Workspace
    let machine: Machine
    @State private var session: Computer?
    @State private var roots = [RemoteFolders.Entry]()
    @State private var selection: RemoteFolders.Entry?
    @State private var failure = ""
    @State private var retry = 0

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack {
                Label(machine.name, systemImage: "laptopcomputer").font(.headline)
                Spacer()
                Menu {
                    Button("Refresh") { retry += 1 }
                    Button("Forget on this device", role: .destructive) {
                        do {
                            let kept = model.machines.filter { $0.id != machine.id }
                            try Computers.save(kept)
                            model.machines = kept
                        } catch { model.error = error.localizedDescription }
                    }
                } label: {
                    Image(systemName: "ellipsis").frame(width: 44, height: 44)
                }.accessibilityLabel(machine.name + " options")
            }.padding(.top, 10)
            if !failure.isEmpty {
                Text(failure).foregroundStyle(.secondary).font(.subheadline)
                Button("Reconnect") { retry += 1 }.foregroundStyle(model.accent).frame(minHeight: 44)
            } else if session == nil { ProgressView("Connecting…") }
            else if roots.isEmpty { Text("No shared folders").foregroundStyle(.secondary) }
            ForEach(roots) { folder in
                Button { selection = folder } label: {
                    HStack(spacing: 14) {
                        Image(systemName: "folder.fill").frame(width: 24).foregroundStyle(model.accent)
                        Text(folder.name)
                        Spacer()
                        Image(systemName: "chevron.right").font(.caption.weight(.semibold)).foregroundStyle(.tertiary)
                    }.frame(minHeight: 52).contentShape(Rectangle())
                }
            }
        }
        .task(id: retry) {
            session = nil
            roots = []
            failure = ""
            do {
                struct Hello: Decodable { let folders: [String] }
                let connection = try await openComputer(key: pairingKey(), record: machine.record)
                try Task.checkCancellation()
                let bytes = try await connection.request(operation: "hello", path: "")
                try Task.checkCancellation()
                roots = try JSONDecoder().decode(Hello.self, from: bytes).folders.map {
                    RemoteFolders.Entry(name: ($0 as NSString).lastPathComponent, path: $0, isDir: true)
                }
                session = connection
            } catch { if !Task.isCancelled { failure = userMessage(error) } }
        }
        .sheet(item: $selection) { folder in
            RemoteFolders(model: model, machine: machine, connection: $session, root: folder)
        }
    }
}

struct RemoteFolders: View {
    struct Entry: Decodable, Identifiable {
        let name: String
        let path: String
        let isDir: Bool
        var id: String { path }
    }
    @ObservedObject var model: Workspace
    let machine: Machine
    @Binding var connection: Computer?
    let root: Entry
    @Environment(\.dismiss) private var dismiss
    @State private var entries = [Entry]()
    @State private var stack = [Entry]()
    @State private var error = ""
    @State private var retry = 0
    @State private var pending: Entry?
    @State private var busy = false

    var body: some View {
        NavigationStack {
            List {
                if busy { ProgressView(pending == nil ? "Connecting…" : "Opening a local copy…") }
                else if !error.isEmpty {
                    Text(error).foregroundStyle(.secondary)
                    Button("Reconnect") { connection = nil; pending = nil; retry += 1 }
                } else {
                    Section("Files") {
                        ForEach(entries) { entry in
                            Button {
                                if entry.isDir { stack.append(entry) } else { pending = entry }
                            } label: {
                                Label { Text(entry.name).foregroundStyle(Color.primary) } icon: {
                                    if entry.isDir { Image(systemName: "folder").foregroundStyle(model.accent) }
                                    else { DocumentIcon(kind: LibraryFiles.kind(URL(fileURLWithPath: entry.name)) ?? "txt") }
                                }
                            }
                        }
                        if entries.isEmpty { Text("No supported files or folders").foregroundStyle(.secondary) }
                    }
                    Text("Edits to these copies stay on this device.").font(.footnote).foregroundStyle(.secondary)
                }
            }
            .navigationTitle(stack.last?.name ?? root.name).navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button(stack.isEmpty ? "Close" : "Back") {
                        if stack.isEmpty { dismiss() } else { _ = stack.popLast(); pending = nil }
                    }
                }
            }
            .task(id: "\(retry):\(pending?.path ?? stack.last?.path ?? "")") { await load() }
        }
    }
    private func load() async {
        busy = true
        error = ""
        defer { if !Task.isCancelled { busy = false } }
        do {
            if connection == nil { connection = try await openComputer(key: pairingKey(), record: machine.record) }
            guard let connection, !Task.isCancelled else { return }
            if let pending {
                try Task.checkCancellation()
                let filename = (pending.name as NSString).lastPathComponent
                guard !filename.isEmpty, !filename.hasPrefix("."), filename == pending.name else { throw CocoaError(.fileReadInvalidFileName) }
                let url = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString).appendingPathComponent(filename)
                let folder = url.deletingLastPathComponent()
                try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false)
                defer { try? FileManager.default.removeItem(at: folder) }
                try await connection.readToFile(path: pending.path, destination: url.path)
                try Task.checkCancellation()
                let files = await Task.detached { LibraryFiles.receive([url], move: true) }.value
                guard !Task.isCancelled else { return }
                if let failure = files.1.first { error = failure; return }
                dismiss()
                model.send("open", files.0)
            } else {
                let folder = stack.last ?? root
                let bytes = try await connection.request(operation: "list", path: folder.path)
                try Task.checkCancellation()
                entries = try JSONDecoder().decode([Entry].self, from: bytes).filter { $0.isDir || LibraryFiles.kind(URL(fileURLWithPath: $0.name)) != nil }
            }
        } catch { if !Task.isCancelled { self.error = userMessage(error) } }
    }
}

func pairingKey() throws -> Data {
        var query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: "com.eliroizman.writan.pairing",
            kSecAttrAccount as String: "client",
            kSecReturnData as String: true
        ]
        var item: CFTypeRef?
        let status = SecItemCopyMatching(query as CFDictionary, &item)
        if status == errSecSuccess, let key = item as? Data { return key }
        guard status == errSecItemNotFound else { throw CocoaError(.fileReadNoPermission) }
        var bytes = [UInt8](repeating: 0, count: 32)
        guard SecRandomCopyBytes(kSecRandomDefault, 32, &bytes) == errSecSuccess else { throw CocoaError(.fileWriteUnknown) }
        let key = Data(bytes)
        query.removeValue(forKey: kSecReturnData as String)
        query[kSecValueData as String] = key
        query[kSecAttrAccessible as String] = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
        guard SecItemAdd(query as CFDictionary, nil) == errSecSuccess else { throw CocoaError(.fileWriteNoPermission) }
        return key
    }
