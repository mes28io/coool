// Which of Apple's push services this build's token belongs to: told by how the build was signed, not by how it was
// compiled (a release build installed from Xcode still talks to the sandbox).

import Foundation

extension PushEnv {
  /// `profile`: the app's `embedded.mobileprovision`. Its `aps-environment` is what the token is for. The App Store and
  /// TestFlight strip the file, so without one it is production (a Simulator has none either, and always uses the
  /// sandbox: say so with `simulator`).
  public static func of(profile: Data?, simulator: Bool = false) -> PushEnv {
    if simulator { return .sandbox }
    guard let profile else { return .production }
    // A signed envelope (CMS) around a property list.
    guard let a = profile.range(of: Data("<?xml".utf8)), let b = profile.range(of: Data("</plist>".utf8), in: a.lowerBound..<profile.endIndex),
      let p = try? PropertyListSerialization.propertyList(from: profile[a.lowerBound..<b.upperBound], format: nil) as? [String: Any],
      let e = (p["Entitlements"] as? [String: Any])?["aps-environment"] as? String
    else { return .sandbox }  // a profile that can't be read is still a build made by hand
    return e == "production" ? .production : .sandbox
  }
}
