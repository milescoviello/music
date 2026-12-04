import Foundation
#if canImport(CryptoKit)
import CryptoKit
#endif

/// The account is the pairing (docs/CONNECT.md, "Trust"): every app signed in to the same
/// music server account is one of its owner's devices, and each can reach the others with
/// no code to type.
///
/// The token is HMAC-SHA256, keyed by the account's password (every app holds it: the
/// Subsonic sign-in needs it), of the user name. Not of the server's address: one device
/// may sign in at the home address and another at the Tailscale one. Every device of the
/// account works out the same token by itself, with or without the home server; a device
/// signed in as anyone else works out another and is refused. A new password is a new
/// token, from the next sign-in on. Tokens made by pairing still work beside it.
enum AccountTrust {
    static func token(for credentials: SubsonicClient.Credentials) -> String {
        let message = "music-connect/1|\(credentials.username.lowercased())"
        let code = HMAC<SHA256>.authenticationCode(
            for: Data(message.utf8),
            using: SymmetricKey(data: Data(credentials.password.utf8))
        )
        return "acct-" + Data(code).map { String(format: "%02x", $0) }.joined()
    }
}
