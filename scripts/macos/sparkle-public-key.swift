import CryptoKit
import Foundation

let encodedSeed = try String(contentsOfFile: CommandLine.arguments[1], encoding: .utf8)
guard let seed = Data(base64Encoded: encodedSeed) else {
    throw CocoaError(.fileReadCorruptFile)
}
let key = try Curve25519.Signing.PrivateKey(rawRepresentation: seed)
print(key.publicKey.rawRepresentation.base64EncodedString())
