import Foundation
#if os(Linux)
import Glibc

struct Logger {
    init(subsystem: String, category: String) {}

    func notice(_ message: String) {
        FileHandle.standardError.write(Data((message + "\n").utf8))
    }
}
#else
import Darwin
import OSLog
#endif

actor DiscordRPC {
    enum Failure: LocalizedError {
        case missingApplicationID, unavailable, disconnected, invalidFrame, rejected

        var errorDescription: String? {
            switch self {
            case .missingApplicationID: "Add a Discord application ID in Settings."
            case .unavailable: "Discord desktop is unavailable."
            case .disconnected: "Discord stopped responding."
            case .invalidFrame: "Discord sent an unexpected response."
            case .rejected: "Discord rejected the Rich Presence request."
            }
        }
    }

    private struct Handshake: Encodable {
        let v = 1
        let client_id: String
    }

    private struct Command: Encodable {
        let cmd = "SET_ACTIVITY"
        let args: Arguments
        let nonce = UUID().uuidString

        struct Arguments: Encodable {
            let pid = getpid()
            let activity: DiscordActivity?

            func encode(to encoder: Encoder) throws {
                var container = encoder.container(keyedBy: CodingKeys.self)
                try container.encode(pid, forKey: .pid)
                try container.encode(activity, forKey: .activity)
            }

            private enum CodingKeys: CodingKey { case pid, activity }
        }
    }

    private struct Reply: Decodable {
        struct Activity: Decodable {
            struct Assets: Decodable {
                let large_image: String?
                let small_image: String?
            }

            let assets: Assets?
        }

        let cmd: String?
        let evt: String?
        let nonce: String?
        let data: Activity?
    }

    private let logger = Logger(subsystem: "org.valhalladev.ReelSignal", category: "Playback")
    private var socket: Int32 = -1
    private var applicationID: String?
    private var lastActivity: DiscordActivity?

    deinit {
        if socket >= 0 { close(socket) }
    }

    func publish(_ activity: DiscordActivity, applicationID: String) throws {
        guard UInt64(applicationID) != nil else { throw Failure.missingApplicationID }
        do {
            if self.applicationID != applicationID {
                disconnect()
                try connect(applicationID)
            }
            try drainPendingFrames()
            guard activity != lastActivity else { return }
            try setActivity(activity)
            lastActivity = activity
        } catch {
            disconnect()
            throw error
        }
    }

    /// Verify the local client without publishing or replacing an activity.
    func verifyConnection(defaultID: String) throws {
        do {
            if socket < 0 {
                guard UInt64(defaultID) != nil else { throw Failure.missingApplicationID }
                try connect(defaultID)
                return
            }
            let challenge = ["nonce": UUID().uuidString]
            let ping = try JSONEncoder().encode(challenge)
            try send(opcode: 3, bytes: ping)
            while true {
                let (opcode, data) = try readFrame()
                switch opcode {
                case 4:
                    let echoed = try JSONDecoder().decode([String: String].self, from: data)
                    guard echoed == challenge else {
                        throw Failure.invalidFrame
                    }
                    return
                case 3: try send(opcode: 4, bytes: data)
                case 2: throw Failure.disconnected
                case 1: continue
                default: throw Failure.invalidFrame
                }
            }
        } catch {
            disconnect()
            throw error
        }
    }

    func clear() throws {
        defer { disconnect() }
        try clearPublishedActivity()
    }

    func clearPublishedActivity() throws {
        guard socket >= 0, lastActivity != nil else { return }
        do {
            try setActivity(nil)
            lastActivity = nil
        } catch {
            disconnect()
            throw error
        }
    }

    private func connect(_ id: String) throws {
        let environment = ProcessInfo.processInfo.environment
        let directories = ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"].compactMap { environment[$0] }
            + [FileManager.default.temporaryDirectory.path, "/tmp"]

        #if os(Linux)
        let discordDirectories = directories + directories.map {
            URL(fileURLWithPath: $0).appendingPathComponent("app/com.discordapp.Discord").path
        }
        #else
        let discordDirectories = directories
        #endif
        for directory in discordDirectories where !directory.isEmpty {
            for index in 0..<10 {
                let path = URL(fileURLWithPath: directory).appendingPathComponent("discord-ipc-\(index)").path
                if open(path) {
                    try send(opcode: 0, bytes: JSONEncoder().encode(Handshake(client_id: id)))
                    let ready = try readReply()
                    guard ready.cmd == "DISPATCH", ready.evt == "READY" else { throw Failure.rejected }
                    applicationID = id
                    return
                }
            }
        }
        throw Failure.unavailable
    }

    private func open(_ path: String) -> Bool {
        var address = sockaddr_un()
        let bytes = Array(path.utf8CString)
        guard bytes.count <= MemoryLayout.size(ofValue: address.sun_path) else { return false }
        address.sun_family = sa_family_t(AF_UNIX)
        #if !os(Linux)
        address.sun_len = UInt8(MemoryLayout<sockaddr_un>.size)
        #endif
        withUnsafeMutableBytes(of: &address.sun_path) { buffer in
            bytes.withUnsafeBytes { buffer.copyBytes(from: $0) }
        }

        #if os(Linux)
        let descriptor = Glibc.socket(AF_UNIX, Int32(SOCK_STREAM.rawValue), 0)
        #else
        let descriptor = Darwin.socket(AF_UNIX, SOCK_STREAM, 0)
        #endif
        guard descriptor >= 0 else { return false }
        #if !os(Linux)
        // Linux suppresses SIGPIPE per send using MSG_NOSIGNAL.
        var noSigPipe: Int32 = 1
        guard setsockopt(descriptor, SOL_SOCKET, SO_NOSIGPIPE, &noSigPipe,
                         socklen_t(MemoryLayout.size(ofValue: noSigPipe))) == 0 else {
            close(descriptor)
            return false
        }
        #endif
        var timeout = timeval(tv_sec: 2, tv_usec: 0)
        guard setsockopt(descriptor, SOL_SOCKET, SO_RCVTIMEO, &timeout,
                         socklen_t(MemoryLayout.size(ofValue: timeout))) == 0,
              setsockopt(descriptor, SOL_SOCKET, SO_SNDTIMEO, &timeout,
                         socklen_t(MemoryLayout.size(ofValue: timeout))) == 0 else {
            close(descriptor)
            return false
        }

        let length = socklen_t(MemoryLayout<sockaddr_un>.size)
        let result = withUnsafePointer(to: &address) { pointer in
            pointer.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                #if os(Linux)
                Glibc.connect(descriptor, $0, length)
                #else
                Darwin.connect(descriptor, $0, length)
                #endif
            }
        }
        guard result == 0 else {
            close(descriptor)
            return false
        }
        socket = descriptor
        return true
    }

    private func disconnect() {
        if socket >= 0 { close(socket) }
        socket = -1
        applicationID = nil
        lastActivity = nil
    }

    private func setActivity(_ activity: DiscordActivity?) throws {
        let command = Command(args: .init(activity: activity))
        try send(opcode: 1, bytes: JSONEncoder().encode(command))
        while true {
            let reply = try readReply()
            guard reply.nonce == command.nonce else { continue }
            guard reply.cmd == command.cmd, reply.evt != "ERROR" else { throw Failure.rejected }
            if activity?.assets?.large_image?.hasPrefix("https://") == true {
                if reply.data?.assets?.large_image?.isEmpty == false {
                    logger.notice("Discord returned the primary artwork in its activity response")
                } else {
                    logger.notice("Discord did not return primary artwork in its activity response")
                }
            }
            return
        }
    }

    private func drainPendingFrames() throws {
        var descriptor = pollfd(fd: socket, events: Int16(POLLIN), revents: 0)
        while poll(&descriptor, 1, 0) > 0 {
            guard descriptor.revents & Int16(POLLERR | POLLHUP | POLLNVAL) == 0 else {
                throw Failure.disconnected
            }
            let (opcode, bytes) = try readFrame()
            if opcode == 3 { try send(opcode: 4, bytes: bytes) }
            if opcode == 2 { throw Failure.disconnected }
        }
    }

    private func readReply() throws -> Reply {
        while true {
            let (opcode, bytes) = try readFrame()
            switch opcode {
            case 1: return try JSONDecoder().decode(Reply.self, from: bytes)
            case 2: throw Failure.disconnected
            case 3: try send(opcode: 4, bytes: bytes)
            default: throw Failure.invalidFrame
            }
        }
    }

    private func send(opcode: UInt32, bytes: Data) throws {
        var header = [opcode.littleEndian, UInt32(bytes.count).littleEndian]
        var data = header.withUnsafeMutableBytes { Data($0) }
        data.append(bytes)
        try data.withUnsafeBytes { buffer in
            var offset = 0
            while offset < buffer.count {
                let start = buffer.baseAddress?.advanced(by: offset)
                #if os(Linux)
                let count = Glibc.send(socket, start, buffer.count - offset, Int32(MSG_NOSIGNAL))
                #else
                let count = Darwin.write(socket, start, buffer.count - offset)
                #endif
                if count < 0, errno == EINTR { continue }
                guard count > 0 else { throw Failure.disconnected }
                offset += count
            }
        }
    }

    private func readFrame() throws -> (UInt32, Data) {
        let header = try read(count: 8)
        let (opcode, length) = header.withUnsafeBytes {
            (UInt32(littleEndian: $0.loadUnaligned(as: UInt32.self)),
             UInt32(littleEndian: $0.loadUnaligned(fromByteOffset: 4, as: UInt32.self)))
        }
        // Reject oversized frames before allocating the payload buffer.
        guard length <= 1_048_576 else { throw Failure.invalidFrame }
        return (opcode, try read(count: Int(length)))
    }

    private func read(count: Int) throws -> Data {
        var data = Data(count: count)
        try data.withUnsafeMutableBytes { buffer in
            var offset = 0
            while offset < count {
                let start = buffer.baseAddress?.advanced(by: offset)
                #if os(Linux)
                let result = Glibc.read(socket, start, count - offset)
                #else
                let result = Darwin.read(socket, start, count - offset)
                #endif
                if result < 0, errno == EINTR { continue }
                guard result > 0 else { throw Failure.disconnected }
                offset += result
            }
        }
        return data
    }
}
