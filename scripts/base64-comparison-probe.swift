import Foundation

public enum ReferenceLoomBase64 {
    public static func decode(_ source: String) -> Data? {
        let source = Array(source.utf8), count = source.count
        guard count % 4 == 0 else { return nil }
        guard count > 0 else { return Data() }
        let padding = source[count - 1] != 61 ? 0 : source[count - 2] == 61 ? 2 : 1
        let digits = digits, wrong: UInt32 = 0x80, whole = count - 4
        var output = [UInt8](repeating: 0, count: count / 4 * 3)
        var place = 0
        var seen: UInt32 = 0
        for index in stride(from: 0, to: whole, by: 4) {
            let first = digits[Int(source[index])], second = digits[Int(source[index &+ 1])]
            let third = digits[Int(source[index &+ 2])], fourth = digits[Int(source[index &+ 3])]
            seen |= first | second | third | fourth
            let bits = first &<< 18 | second &<< 12 | third &<< 6 | fourth
            output[place] = UInt8(truncatingIfNeeded: bits &>> 16)
            output[place &+ 1] = UInt8(truncatingIfNeeded: bits &>> 8)
            output[place &+ 2] = UInt8(truncatingIfNeeded: bits)
            place &+= 3
        }
        var bits: UInt32 = 0
        for index in 0..<4 {
            let digit = index < 4 - padding ? digits[Int(source[whole + index])] : 0
            seen |= digit
            bits = bits << 6 | digit
        }
        guard seen < wrong, padding == 0 || bits & (padding == 1 ? 0xFF : 0xFFFF) == 0 else { return nil }
        output[place] = UInt8(truncatingIfNeeded: bits >> 16)
        output[place + 1] = UInt8(truncatingIfNeeded: bits >> 8)
        output[place + 2] = UInt8(truncatingIfNeeded: bits)
        return Data(output.prefix(output.count - padding))
    }

    private static let digits: [UInt32] = {
        var table = [UInt32](repeating: 0x80, count: 256)
        for (value, byte) in "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/".utf8.enumerated() { table[Int(byte)] = UInt32(value) }
        return table
    }()
}


struct RNG{var s:UInt64=1231232;mutating func next(_ m:Int)->Int{s=s&*6364136223846793005&+1;return Int((s>>32)%UInt64(m))}}
var rng=RNG()
let symbols=Array("ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/=!?\n\r\t".utf8)
for i in 0..<160_000 {
    let length=rng.next(120)
    let base=Data((0..<length).map{_ in UInt8(rng.next(256))}).base64EncodedString()
    var bytes=Array(base.utf8)
    if i%3==0,!bytes.isEmpty {bytes[rng.next(bytes.count)]=symbols[rng.next(symbols.count)]}
    if i%11==0 {bytes.append(61)}
    if i%17==0 {bytes.append(contentsOf:[0xff,0xff])}
    if i%19==0 {bytes=Array(repeating:61,count:rng.next(40))}
    let t=String(decoding:bytes,as:UTF8.self)
    let a=ReferenceLoomBase64.decode(t), b=LoomBase64.decode(t)
    if a != b { print("DIFF",t.debugDescription,a?.count as Any,b?.count as Any);exit(1)}
}
print("PARITY 160000/160000")
for size in [32,1024,65536,1_048_576] {
    let t=Data((0..<size).map{_ in UInt8(rng.next(256))}).base64EncodedString()
    let repeats=max(3,8_000_000/size)
    var times=[[Double](),[Double]()]
    var checksum=[Int](repeating:0,count:2)
    for series in 0..<6 {for j in 0..<2 {
        let k=(series+j)%2
        let now=DispatchTime.now().uptimeNanoseconds
        for _ in 0..<repeats {let data=(k==0 ? ReferenceLoomBase64.decode(t): LoomBase64.decode(t))!;checksum[k]+=Int(data[data.startIndex])}
        times[k].append(Double(DispatchTime.now().uptimeNanoseconds-now)/1e6)
    }}
    let a=times[0].sorted()[3],b=times[1].sorted()[3]
    print("SIZE",size,"base",a,"native",b,"ratio",a/b,"checksum",checksum)
}
