// Reads a folder as an app from Apple's own toolbox would: FileManager, and the
// comparison that Finder uses for names.
import Foundation

let words = CommandLine.arguments
let folder = URL(fileURLWithPath: words[2])
let start = DispatchTime.now()
let count: Int
if words[1] == "names" {
    var names = try FileManager.default.contentsOfDirectory(atPath: folder.path).filter { !$0.hasPrefix(".") }
    names.sort { $0.localizedStandardCompare($1) == .orderedAscending }
    count = names.count
} else {
    let keys: Set<URLResourceKey> = [.nameKey, .isDirectoryKey, .fileSizeKey, .contentModificationDateKey,
                                     .creationDateKey, .addedToDirectoryDateKey]
    let urls = try FileManager.default.contentsOfDirectory(at: folder, includingPropertiesForKeys: Array(keys),
                                                           options: .skipsHiddenFiles)
    var items = try urls.map { try $0.resourceValues(forKeys: keys) }
    items.sort {
        let (a, b) = ($0.fileSize ?? 0, $1.fileSize ?? 0)
        return a != b ? a > b : ($0.name ?? "").localizedStandardCompare($1.name ?? "") == .orderedAscending
    }
    count = items.count
}
let ms = Double(DispatchTime.now().uptimeNanoseconds - start.uptimeNanoseconds) / 1e6
print(String(format: "%.3f %d", ms, count))
