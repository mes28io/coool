// A direct SecItem caller for coool's wall test (lanewall.rs `real_walls_close_the_keychain_and_the_persons_agy_login`):
// `secitem <keychain file> <its password> <service>` looks up a generic password the test itself made in a scratch
// keychain under /private/tmp (never the person's keychain): first in that file's legacy keychain, then in the
// data-protection keychain. Prints `legacy <status>` and `dataprotection <status>` (0: found the test's fixture).
import Foundation
import Security

let a = CommandLine.arguments
var kc: SecKeychain?
var st = SecKeychainOpen(a[1], &kc)
var legacy = st
if st == 0 {
    st = SecKeychainUnlock(kc, UInt32(a[2].utf8.count), a[2], true)
    legacy = st
    if st == 0 {
        let q: [String: Any] = [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: a[3], kSecMatchSearchList as String: [kc!], kSecReturnData as String: true, kSecMatchLimit as String: kSecMatchLimitOne]
        var out: CFTypeRef?
        legacy = SecItemCopyMatching(q as CFDictionary, &out)
        if legacy == 0, (out as? Data).flatMap({ String(data: $0, encoding: .utf8) }) != "FIXTURE" { legacy = -1 }
    }
}
print("legacy \(legacy)")
let dq: [String: Any] = [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: a[3], kSecUseDataProtectionKeychain as String: true, kSecReturnAttributes as String: true]
var dout: CFTypeRef?
print("dataprotection \(SecItemCopyMatching(dq as CFDictionary, &dout))")
