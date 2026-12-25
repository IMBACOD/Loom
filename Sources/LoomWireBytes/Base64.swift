import Foundation

public enum LoomBase64 {
    public static func decode(_ source: String) -> Data? {
        let bytes = source.utf8, count = bytes.count
        guard count % 4 == 0 else { return nil }
        guard count > 0 else { return Data() }
        let last = Array(bytes.suffix(4))
        let padding = last[3] != 61 ? 0 : last[2] == 61 ? 2 : 1
        if padding > 0 {
            let digit: Int
            switch last[3 - padding] {
            case 65...90: digit = Int(last[3 - padding]) - 65
            case 97...122: digit = Int(last[3 - padding]) - 97 + 26
            case 48...57: digit = Int(last[3 - padding]) - 48 + 52
            case 43: digit = 62
            case 47: digit = 63
            default: return nil
            }
            guard digit & (padding == 1 ? 3 : 15) == 0 else { return nil }
        }
        guard let output = Data(base64Encoded: source), output.count == count / 4 * 3 - padding else { return nil }
        return output
    }
}
