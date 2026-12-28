import AppKit
import CAnyCU

// One binary, three modes (and `--check-access`, which the app runs to ask macOS what it allows, and in dev
// builds `--render-ui <folder>`, which draws the onboarding to PNG files):
//   AnyCU --cli <command…>   dev/test CLI under the app's identity
//   AnyCU --headless         runtime + agent socket, no UI (tests)
//   AnyCU                    the app
LaunchRules.noteOwnStart(us_note_start)
let args = CommandLine.arguments
if let i = args.firstIndex(of: "--check-access") {
    // Asked by the running app: what macOS allows a new process. No window, no state.
    exit(us_check_access(i + 1 < args.count ? args[i + 1] : nil))
}
let render = args.firstIndex(of: "--render-ui")
if args.contains("--cli") || args.contains("--headless") || render != nil {
    // ScreenCaptureKit and CoreGraphics need a window-server connection, which
    // NSApplication sets up. Accessory policy: no Dock icon, no menu bar.
    let app = NSApplication.shared
    app.setActivationPolicy(.prohibited)
}
if args.contains("--cli") {
    let cargs = args.map { strdup($0) }
    var ptrs: [UnsafePointer<CChar>?] = cargs.map { UnsafePointer($0) }
    let code = ptrs.withUnsafeMutableBufferPointer { buf in
        us_cli_main(Int32(args.count), buf.baseAddress)
    }
    exit(code)
}
if let render {
    exit(MainActor.assumeIsolated { RenderUI.run(render + 1 < args.count ? args[render + 1] : nil) })
}
if args.contains("--headless") {
    exit(us_headless_main())
}
AnyCUApp.main()
