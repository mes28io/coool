// Real key presses for the flow2 e2e (app/scripts/flow2-e2e.sh): `keypost <pid> <key> [cmd] [shift] [opt] [ctrl]` brings
// the app with that pid to the front, then posts the key down and up as HID events, the way a keyboard does, so they go
// through macOS, the app's menus and WebKit as a person's would (a test's synthetic DOM events skip all three).
// Keys: a single letter or digit, `[`, `]`, return, escape, tab, space, down, up, left, right, delete.
// The posting process (or the app that launched it) needs Accessibility permission.
import AppKit
import CoreGraphics

let args = CommandLine.arguments
guard args.count >= 3, let pid = Int32(args[1]) else {
    FileHandle.standardError.write("usage: keypost <pid> <key> [cmd] [shift] [opt] [ctrl]\n".data(using: .utf8)!)
    exit(2)
}
let codes: [String: CGKeyCode] = [
    "a": 0, "s": 1, "d": 2, "f": 3, "h": 4, "g": 5, "z": 6, "x": 7, "c": 8, "v": 9, "b": 11, "q": 12, "w": 13, "e": 14, "r": 15,
    "y": 16, "t": 17, "1": 18, "2": 19, "3": 20, "4": 21, "6": 22, "5": 23, "9": 25, "7": 26, "8": 28, "0": 29, "]": 30, "o": 31,
    "u": 32, "[": 33, "i": 34, "p": 35, "return": 36, "l": 37, "j": 38, "k": 40, "n": 45, "m": 46, "tab": 48, "space": 49,
    "delete": 51, "escape": 53, "left": 123, "right": 124, "down": 125, "up": 126,
]
guard let code = codes[args[2].lowercased()] else {
    FileHandle.standardError.write("unknown key \(args[2])\n".data(using: .utf8)!)
    exit(2)
}
var flags: CGEventFlags = []
for m in args.dropFirst(3) {
    switch m {
    case "cmd": flags.insert(.maskCommand)
    case "shift": flags.insert(.maskShift)
    case "opt": flags.insert(.maskAlternate)
    case "ctrl": flags.insert(.maskControl)
    default: break
    }
}
if let app = NSRunningApplication(processIdentifier: pid), !app.isActive {
    app.activate()
    let end = Date().addingTimeInterval(2)
    while !app.isActive && Date() < end { usleep(50_000) }
}
usleep(150_000)
let src = CGEventSource(stateID: .hidSystemState)
for down in [true, false] {
    let e = CGEvent(keyboardEventSource: src, virtualKey: code, keyDown: down)!
    e.flags = flags
    e.post(tap: .cghidEventTap)
    usleep(40_000)
}
let front = NSWorkspace.shared.frontmostApplication?.processIdentifier ?? -1
print(front == pid ? "posted" : "posted (front pid \(front), not \(pid))")
