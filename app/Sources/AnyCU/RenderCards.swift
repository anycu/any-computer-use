import SwiftUI

/// The approval cards `AnyCU --render-ui` draws: every kind, at the width the preview gives them, in full and
/// as under an open deck ("compact"). The texts are copies of what the core writes (named beside each): change them together.
@MainActor
enum RenderCards {
    /// `save`: view, size, file name. Prints the cards taller than the room the preview keeps for them, at every width it
    /// may give them (184: in the narrowest stacked deck). The room is measured with real glass, as the app does it.
    static func draw(_ look: String, _ save: (AnyView, CGSize, String) -> Void) {
        for (name, a) in cards() {
            for compact in [false, true] {
                for width: CGFloat in [184, 200, 300, 320, 480] where look == "light" {
                    let card = ApprovalCard(approval: a, compact: compact).frame(width: width).fixedSize(horizontal: false, vertical: true)
                    let height = NSHostingView(rootView: card).fittingSize.height
                    PanelGlass.flat = false
                    let room = PreviewController.approvalHeight(a, width: width, compact: compact)
                    PanelGlass.flat = true
                    if height > room {
                        print("card-\(name)\(compact ? "-compact" : ""), \(Int(width)) wide: \(height) points high, the preview has room for \(room)")
                    }
                }
                // (The longest button names also at the narrowest width.)
                for width: CGFloat in name == "user-step" ? [300, 184] : [300] {
                    let card = ApprovalCard(approval: a, compact: compact).frame(width: width).fixedSize(horizontal: false, vertical: true)
                    let height = NSHostingView(rootView: card).fittingSize.height
                    save(AnyView(card.padding(10)), CGSize(width: width + 20, height: height + 20),
                         "\(look)-card-\(name)\(compact ? "-compact" : "")\(width == 300 ? "" : "-narrow")")
                }
            }
        }
    }

    private static func cards() -> [(String, ApprovalInfo)] {
        let claude = "~/.local/share/claude/versions/2.1.357 (signed: com.anthropic.claude-code, team Q6L2SF6YDW)"
        func card(_ kind: String, _ title: String, _ detail: String, app: String = "Google Chrome", bundle: String = "com.google.Chrome",
                  canContinue: Bool? = nil, asked: Bool? = nil, shown: Bool? = nil, through: String? = nil, critical: String? = nil) -> ApprovalInfo {
            // `Runtime::ask_card` adds the program only when no signer vouches for it (`newcomers.rs` `vouched`, `who`).
            let detail = through.map { "\(detail)\nConnected through \($0)." } ?? detail
            let now = Date().timeIntervalSince1970
            return ApprovalInfo(id: 1, run: "r1", agent: "Claude Code", app: app, bundle_id: bundle, kind: kind, title: title, detail: detail,
                                created: now, expires: now + 299, can_continue: canContinue, asked: asked, shown: shown, critical: critical)
        }
        // policy `hand_off` in `Policy::check`, with the place `Hand::ask` puts before it.
        let signIn = "Claude Code needs you to sign in", never = "github.com in Google Chrome. AnyCU never types passwords."
        // handoff.rs `ask_user`: the agent's own words, at most 140 characters.
        let step = "Claude Code asks you to: \"Solve the CAPTCHA\""
        let long = "Claude Code asks you to: \"Open the message from your bank on your phone, approve the transfer of 1,240 euros, then come back to this window when it says it is done\""
        // newcomers.rs `detail`.
        let new = "It is new to AnyCU. It would work in your apps under your rules."
        let runs = "A terminal runs what is typed as a command.", cursor = "com.todesktop.230313mzl4w4u92"
        return [
            // policy `ask_button`, `Risk::detail`
            ("post", card("risky", "Claude Code wants to click \"Post\" in Google Chrome", "This may send or post something for you, which can't be taken back.")),
            ("pay", card("risky", "Claude Code wants to click \"Place your order\" on shop.example.com", "This may spend money or place an order.", critical: "money")),
            ("post-not-signed", card("risky", "Claude Code (other program) wants to click \"Post\" in Google Chrome", "This may send or post something for you, which can't be taken back.",
                                     through: "/opt/homebrew/bin/node (not signed by a developer)")),
            // policy `risky_decision`
            ("send", card("risky", "Claude Code wants to send in Slack", "In this app, Return (or this shortcut) usually sends the message.",
                          app: "Slack", bundle: "com.tinyspeck.slackmacgap")),
            // policy `file_decision`
            ("delete", card("risky", "Claude Code wants to delete 3 items immediately (not to the Trash)",
                            "This can't be undone. Items: Invoice 2026-11.pdf, Budget draft.numbers, IMG_4021.heic.", app: "Finder", bundle: "com.apple.finder", critical: "delete")),
            // policy `ask_button`: a delete in an app, which has a Trash of its own or none
            ("delete-button", card("risky", "Claude Code wants to click \"Delete\" in Mail", "This may delete something for good.", app: "Mail", bundle: "com.apple.mail")),
            // policy `file_decision`, a move to the Trash: it asks only when the items can't be told
            ("trash", card("risky", "Claude Code wants to act on files in Finder, but AnyCU can't tell which",
                           "Check the window before allowing it: AnyCU couldn't identify the items this affects.", app: "Finder", bundle: "com.apple.finder")),
            // policy `check`, the place as tools.rs (`dest`) or the extension's site gives it
            ("sensitive-site", card("risky", "Claude Code wants to type a card number ending 4242 into Google Chrome",
                                    "It would go to shop.example.com. Typing it into a page counts as sending it to the site.", critical: "money")),
            ("sensitive-window", card("risky", "Claude Code wants to type a card number ending 4242 into Google Chrome",
                                      "It would go to Google Chrome, the page titled \"Checkout – Example Shop\" (the title is the page's own words, not a verified site). Typing it into a page counts as sending it to the site.", critical: "money")),
            ("sensitive-window-not-signed", card("risky", "Claude Code (other program) wants to type a card number ending 4242 into Google Chrome",
                                                 "It would go to Google Chrome, the page titled \"Checkout – Example Shop\" (the title is the page's own words, not a verified site). Typing it into a page counts as sending it to the site.",
                                                 through: "/opt/homebrew/bin/node (not signed by a developer)", critical: "money")),
            // web.rs `site_ok`
            ("website", card("site", "Use en.wikipedia.org in Google Chrome", "This agent hasn't been allowed on this website yet. \"Always allow\" stops asking for it.")),
            ("files-on-this-mac", card("site", "Use files on this Mac in Google Chrome",
                                       "The agent could read any file the browser can open. \"Always allow\" stops asking for all of them.")),
            // policy `check`: an app set to "Ask first", and the mode "Ask every step" (`ask_step`)
            ("app", card("app_access", "Let Claude Code use Notes?", "Claude Code wants to look at what's in Notes. It works in the background; you can pause or stop it at any time.",
                         app: "Notes", bundle: "com.apple.Notes")),
            ("step", card("step", "Claude Code wants to click \"New Note\" in Notes", "", app: "Notes", bundle: "com.apple.Notes")),
            ("step-long-name", card("step", "Claude Code wants to click in Notes", "The control is called \"Meeting notes from Thursday with the whole design team, seco…\".", app: "Notes", bundle: "com.apple.Notes")),
            ("step-no-name", card("step", "Claude Code wants to click in Notes", "AnyCU can't read a name on this control.", app: "Notes", bundle: "com.apple.Notes")),
            // policy `terminal_decision`: the text as typed (600 characters of a longer one), a key, and "can't tell"
            ("terminal", card("risky", "Let Claude Code type into the terminal in Cursor?", "It would type “npm run build⏎”. \(runs)", app: "Cursor", bundle: cursor)),
            ("terminal-key", card("risky", "Let Claude Code type into the terminal in Cursor?", "It would press ctrl+c. \(runs)", app: "Cursor", bundle: cursor)),
            ("terminal-maybe", card("risky", "Let Claude Code type into Zed?", "It would type “git status⏎”. AnyCU can't tell whether this goes into the app's terminal. \(runs)", app: "Zed", bundle: "dev.zed.Zed")),
            ("terminal-longest", card("risky", "Let Claude Code (other program) type into the terminal in Cursor?",
                                      "It would type “\(String(String(repeating: "git add -A && git commit -m \"Tidy the build\" && ", count: 13).prefix(600)))”. \(runs)",
                                      app: "Cursor", bundle: cursor, through: "/opt/homebrew/bin/node (not signed by a developer)")),
            ("sign-in", card("hand_off", signIn, never, canContinue: false, asked: false)),
            ("sign-in-can-continue", card("hand_off", signIn, never + " \"Let it continue\" clicks \"Sign in\".", canContinue: true, asked: false)),
            // handoff.rs `after_show`
            ("sign-in-shown", card("hand_off", signIn, never, canContinue: true, asked: false, shown: true)),
            ("user-step", card("hand_off", step, "github.com in Google Chrome.", canContinue: false, asked: true)),
            ("user-step-shown", card("hand_off", step, "github.com in Google Chrome.", canContinue: false, asked: true, shown: true)),
            ("user-step-longest", card("hand_off", long, "bank.example.com in Google Chrome.", canContinue: false, asked: true)),
            ("new-program", card("new_agent", "Let Claude Code use AnyCU?", "Connected through \(claude).\n\n\(new) You are asked once.", app: "AnyCU", bundle: "io.github.anycu.mac")),
            ("new-program-unknown", card("new_agent", "Let Claude Code use AnyCU?", "AnyCU can't tell which program this is.\n\n\(new) You will be asked again the next time it connects.", app: "AnyCU", bundle: "io.github.anycu.mac")),
        ]
    }
}
