import XCTest
@testable import LoomAsepriteImport

final class PermanentBoundedGroupTests: XCTestCase {
    private func layer(_ name: String, group: Bool, level: Int, opacity: Int, blend: Int = 0) -> [UInt8] {
        let l = AsepriteBuilder()
        [1, group ? 1 : 0, level, 0, 0, blend].forEach(l.u16)
        l.u8(opacity)
        l.zeros(3)
        l.string(name)
        return l.bytes
    }

    private func frame(width: Int, height: Int, chunks: [(Int, [UInt8])]) -> [UInt8] {
        let file = AsepriteBuilder(), body = AsepriteBuilder()
        file.header(frames: 1, width: width, height: height, depth: 32, flags: 3)
        for (type, bytes) in chunks { body.chunk(type, bytes) }
        file.bytes += file.frame(body.bytes, duration: 100, chunkCount: chunks.count)
        return file.build()
    }

    func testOffsetNestedGroupsAreClippedWithoutLosingTheirOpacity() throws {
        let side = 8, red: [UInt8] = [255, 0, 0, 255]
        let bytes = frame(width: side, height: side, chunks: [
            (0x2004, layer("outer", group: true, level: 0, opacity: 128)),
            (0x2004, layer("inner", group: true, level: 1, opacity: 128)),
            (0x2004, layer("art", group: false, level: 2, opacity: 255)),
            (0x2005, rawCel(layer: 2, x: -1, y: 6, width: 3, height: 3, pixels: Array(repeating: red, count: 9).flatMap { $0 }))
        ])
        let actual = try LoomAseprite.parse(bytes).compositedFrames()[0].pixels
        var expected = [UInt8](repeating: 0, count: side * side * 4)
        for y in 6 ..< 8 {
            for x in 0 ..< 2 {
                let i = (y * side + x) * 4
                expected.replaceSubrange(i ..< i + 4, with: [255, 0, 0, 64])
            }
        }
        XCTAssertEqual(actual, expected)
    }

    func testLinkedCelBoundsUseItsPlacementAndReferencedDimensions() throws {
        let side = 8, red: [UInt8] = [255, 0, 0, 255]
        let file = AsepriteBuilder(), first = AsepriteBuilder(), second = AsepriteBuilder()
        file.header(frames: 2, width: side, height: side, depth: 32, flags: 3)
        first.chunk(0x2004, layer("group", group: true, level: 0, opacity: 128))
        first.chunk(0x2004, layer("art", group: false, level: 1, opacity: 255))
        first.chunk(0x2005, rawCel(layer: 1, x: 1, y: 1, width: 2, height: 2, pixels: Array(repeating: red, count: 4).flatMap { $0 }))
        second.chunk(0x2005, linkedCel(layer: 1, x: 7, y: 7, frame: 0))
        file.bytes += file.frame(first.bytes, duration: 100, chunkCount: 3)
        file.bytes += file.frame(second.bytes, duration: 200, chunkCount: 1)
        let actual = try LoomAseprite.parse(file.build()).compositedFrames()
        var expected = [UInt8](repeating: 0, count: side * side * 4)
        expected.replaceSubrange(expected.count - 4 ..< expected.count, with: [255, 0, 0, 128])
        XCTAssertEqual(actual[1].duration, 200)
        XCTAssertEqual(actual[1].pixels, expected)
    }

    func testOffCanvasGroupStillRejectsUnknownBlendMode() throws {
        let bytes = frame(width: 4, height: 4, chunks: [
            (0x2004, layer("group", group: true, level: 0, opacity: 128)),
            (0x2004, layer("art", group: false, level: 1, opacity: 255, blend: 19)),
            (0x2005, rawCel(layer: 1, x: -9, y: 6, width: 1, height: 1, pixels: [1, 2, 3, 255]))
        ])
        XCTAssertThrowsError(try LoomAseprite.parse(bytes).compositedFrames()) {
            XCTAssertTrue(String(describing: $0).contains("blend mode 19"))
        }
    }
}
