import SwiftUI

private struct Repository: Decodable, Identifiable {
    let full_name: String
    let default_branch: String
    let description: String?
    var id: String { full_name }
}

private struct ThemeFile: Decodable, Identifiable {
    let path: String
    let type: String
    let size: Int?
    var label: String?
    var id: String { path }
}

private enum ThemeSource {
    struct Results: Decodable { let items: [Repository] }
    struct Tree: Decodable { let tree: [ThemeFile] }
    struct Manifest: Decodable {
        struct Contributions: Decodable {
            struct Theme: Decodable { let label: String?; let path: String }
            let themes: [Theme]
        }
        let contributes: Contributions
    }

    static func rawFile(_ repo: Repository, _ path: String) -> URL {
        URL(string: "https://raw.githubusercontent.com")!.appendingPathComponent(repo.id)
            .appendingPathComponent(repo.default_branch).appendingPathComponent(path)
    }

    static func fetch(_ url: URL, raw: Bool = false) async throws -> Data {
        guard url.scheme == "https", url.user == nil, url.password == nil, url.port == nil,
              ["api.github.com","raw.githubusercontent.com"].contains(url.host ?? "") else { throw URLError(.badURL) }
        var request = URLRequest(url: url, timeoutInterval: 12)
        request.setValue("Writan-iOS", forHTTPHeaderField: "User-Agent")
        request.setValue(raw ? "application/vnd.github.raw+json" : "application/vnd.github+json", forHTTPHeaderField: "Accept")
        let (file, response) = try await URLSession.shared.download(for: request)
        defer { try? FileManager.default.removeItem(at: file) }
        let status = (response as? HTTPURLResponse)?.statusCode
        if status == 403 || status == 429 { throw Failure.Rejected(message: "GitHub’s request limit was reached. Try again later.") }
        guard status == 200 else { throw URLError(.resourceUnavailable) }
        let limit = raw ? 1_048_576 : 4_194_304
        let input = try FileHandle(forReadingFrom: file)
        defer { try? input.close() }
        let data = try input.read(upToCount: limit + 1) ?? Data()
        guard data.count <= limit else { throw URLError(.dataLengthExceedsMaximum) }
        return data
    }

    static func search(_ query: String) async throws -> [Repository] {
        var url = URLComponents(string: "https://api.github.com/search/repositories")!
        let term = query.isEmpty ? "topic:vscode-theme theme in:name" : query + " theme"
        url.queryItems = [URLQueryItem(name: "q", value: term), URLQueryItem(name: "per_page", value: "25")]
        let data = try await fetch(url.url!)
        return try JSONDecoder().decode(Results.self, from: data).items
    }

    static func files(_ repo: Repository) async throws -> [ThemeFile] {
        if let data = try? await fetch(rawFile(repo, "package.json"), raw: true),
           let manifest = try? JSONDecoder().decode(Manifest.self, from: data) {
            let choices = manifest.contributes.themes.compactMap { theme -> ThemeFile? in
                let path = theme.path.hasPrefix("./") ? String(theme.path.dropFirst(2)) : theme.path
                guard !path.hasPrefix("/"), !path.split(separator: "/").contains(".."),
                      ["json","jsonc"].contains((path as NSString).pathExtension.lowercased()) else { return nil }
                return ThemeFile(path: path, type: "blob", size: nil, label: theme.label)
            }
            if !choices.isEmpty { return choices }
        }
        try Task.checkCancellation()
        let url = URL(string: "https://api.github.com/repos")!.appendingPathComponent(repo.id)
            .appendingPathComponent("git/trees").appendingPathComponent(repo.default_branch)
            .appending(queryItems: [URLQueryItem(name: "recursive", value: "1")])
        let data = try await fetch(url)
        return try JSONDecoder().decode(Tree.self, from: data).tree.filter { file in
            let path = file.path.lowercased()
            let name = (path as NSString).lastPathComponent
            return file.type == "blob" && (file.size ?? 0) <= 1_048_576 &&
                (name.hasSuffix(".json") || name.hasSuffix(".jsonc")) &&
                !["package.json","package-lock.json","tsconfig.json","settings.json"].contains(name) &&
                (!path.contains("/") || ["theme","color","palette","dist/","styles/"].contains(where: { path.contains($0) }))
        }.sorted { $0.path.localizedStandardCompare($1.path) == .orderedAscending }
    }

    static func read(_ url: URL, name: String) async throws -> Palette {
        let data = try await fetch(url, raw: true)
        do { return try Palette.read(data, name: name) }
        catch { throw Failure.Rejected(message: "This file doesn’t contain a supported colour theme.") }
    }
}

struct GitHubThemes: View {
    @ObservedObject var model: Workspace
    @State private var query = ""
    @State private var repositories = [Repository]()
    @State private var busy = false
    @State private var failure = ""
    @State private var retry = 0

    var body: some View {
        List {
            if busy { ProgressView("Searching GitHub…") }
            else if !failure.isEmpty {
                Text(failure).foregroundStyle(.secondary)
                Button("Try again") { retry += 1 }
            } else if repositories.isEmpty { Text("No matching themes").foregroundStyle(.secondary) }
            else {
                Section(query.isEmpty ? "Popular VS Code themes" : "Repositories") {
                    ForEach(repositories) { repo in
                        NavigationLink {
                            RepositoryThemes(model: model, repo: repo)
                        } label: {
                            VStack(alignment: .leading, spacing: 5) {
                                Text(repo.id).font(.body.weight(.medium))
                                if let summary = repo.description { Text(summary).font(.footnote).foregroundStyle(.secondary).lineLimit(2) }
                            }.padding(.vertical, 4)
                        }
                    }
                }
            }
        }
        .navigationTitle("GitHub themes").navigationBarTitleDisplayMode(.inline)
        .searchable(text: $query, placement: .navigationBarDrawer(displayMode: .always), prompt: "Theme name or GitHub file URL")
        .textInputAutocapitalization(.never).autocorrectionDisabled()
        .task(id: String(retry) + ":" + query) {
            let term = query.trimmingCharacters(in: .whitespacesAndNewlines)
            failure = ""
            defer { if !Task.isCancelled { busy = false } }
            do {
                if !term.isEmpty { try await Task.sleep(nanoseconds: 550_000_000) }
                busy = true
                if term.contains("://") {
                    guard var parts = URLComponents(string: term), var host = parts.host else { throw URLError(.badURL) }
                    var path = parts.path.split(separator: "/").map(String.init)
                    if host == "github.com", path.count >= 5, path[2] == "blob" {
                        host = "raw.githubusercontent.com"
                        path.remove(at: 2)
                        parts.path = "/" + path.joined(separator: "/")
                        parts.host = host
                    }
                    guard host == "raw.githubusercontent.com", path.count >= 4, let url = parts.url,
                          ["json","jsonc"].contains(url.pathExtension.lowercased()) else { throw URLError(.badURL) }
                    let theme = try await ThemeSource.read(url, name: url.deletingPathExtension().lastPathComponent)
                    try Task.checkCancellation()
                    model.draft = theme
                } else {
                    let found = try await ThemeSource.search(term)
                    try Task.checkCancellation()
                    repositories = found
                }
            } catch { if !Task.isCancelled { failure = userMessage(error) } }
        }
    }
}

private struct RepositoryThemes: View {
    @ObservedObject var model: Workspace
    let repo: Repository
    @State private var files: [ThemeFile]?
    @State private var selection: ThemeFile?
    @State private var failure = ""
    @State private var retry = 0

    var body: some View {
        List {
            if !failure.isEmpty {
                Text(failure).foregroundStyle(.secondary)
                Button("Try again") { retry += 1 }
            }
            if let files {
                if files.isEmpty { Text("No theme files found in this repository.") }
                ForEach(files) { file in
                    Button { selection = file } label: {
                        HStack {
                            Text(file.label ?? file.path).foregroundStyle(.primary)
                            Spacer()
                            if selection?.id == file.id { ProgressView() }
                            else { Image(systemName: "arrow.down.circle") }
                        }
                    }.disabled(selection != nil)
                }
            } else if failure.isEmpty { ProgressView("Finding theme files…") }
        }
        .navigationTitle(repo.id).navigationBarTitleDisplayMode(.inline)
        .task(id: retry) {
            failure = ""
            do { files = try await ThemeSource.files(repo) }
            catch { if !Task.isCancelled { failure = userMessage(error) } }
        }
        .task(id: selection?.id) {
            guard let file = selection else { return }
            defer { selection = nil }
            failure = ""
            do {
                let url = ThemeSource.rawFile(repo, file.path)
                let theme = try await ThemeSource.read(url, name: ((file.path as NSString).lastPathComponent as NSString).deletingPathExtension)
                try Task.checkCancellation()
                model.draft = theme
            } catch { if !Task.isCancelled { failure = userMessage(error) } }
        }
    }
}
