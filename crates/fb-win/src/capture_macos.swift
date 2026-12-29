import Foundation
import ScreenCaptureKit
import CoreGraphics

@main
struct Capture {
    static func main() async {
        let output = FileHandle.standardOutput
        do {
            let content = try await SCShareableContent.excludingDesktopWindows(
                false, onScreenWindowsOnly: true)
            guard let point = CGEvent(source: nil)?.location,
                  let display = content.displays.first(where: {
                      CGDisplayBounds($0.displayID).contains(point)
                  }),
                  let mode = CGDisplayCopyDisplayMode(display.displayID) else { return }
            let width = mode.pixelWidth
            let height = mode.pixelHeight
            guard width > 0, height > 0, width <= 33_554_432 / height else { return }

            let filter = SCContentFilter(display: display, excludingWindows: [])
            let config = SCStreamConfiguration()
            config.width = width
            config.height = height
            config.showsCursor = false
            output.write(Data([0x52]))
            guard FileHandle.standardInput.readData(ofLength: 1) == Data([0x47]) else { return }
            let image = try await SCScreenshotManager.captureImage(
                contentFilter: filter, configuration: config)
            guard image.width == width, image.height == height,
                  let space = CGColorSpace(name: CGColorSpace.sRGB),
                  let context = CGContext(data: nil, width: width, height: height,
                    bitsPerComponent: 8, bytesPerRow: width * 4, space: space,
                    bitmapInfo: CGBitmapInfo.byteOrder32Big.rawValue |
                        CGImageAlphaInfo.premultipliedLast.rawValue) else { return }
            context.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
            guard let pixels = context.data else { return }
            let header = [UInt32(width).littleEndian, UInt32(height).littleEndian]
            header.withUnsafeBytes { output.write(Data($0)) }
            output.write(Data(bytes: pixels, count: width * height * 4))
        } catch {
            // No error descriptions, window titles or screen data in logs.
            return
        }
    }
}
