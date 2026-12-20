import CoreGraphics
import Foundation
guard let p = CGEvent(source: nil)?.location else { exit(1) }
print("\(Int(p.x.rounded())),\(Int(p.y.rounded()))")
