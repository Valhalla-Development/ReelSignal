import json
import os
import socket
import struct
import subprocess
import sys
import tempfile


def receive(stream):
    opcode, size = struct.unpack("<II", stream.read(8))
    return opcode, json.loads(stream.read(size))


def send(connection, opcode, message):
    data = json.dumps(message).encode()
    connection.sendall(struct.pack("<II", opcode, len(data)) + data)


def ready(connection, stream):
    opcode, handshake = receive(stream)
    assert opcode == 0 and handshake["client_id"] == "123"
    send(connection, 1, {"cmd": "DISPATCH", "evt": "READY"})


with tempfile.TemporaryDirectory(dir="/tmp") as directory, socket.socket(socket.AF_UNIX) as server:
    server.bind(os.path.join(directory, "discord-ipc-0"))
    server.listen()
    server.settimeout(5)
    with subprocess.Popen(sys.argv[1:], env={**os.environ, "XDG_RUNTIME_DIR": directory}) as client:
        try:
            connection, _ = server.accept()
            with connection, connection.makefile("rb") as stream:
                connection.settimeout(5)
                ready(connection, stream)
                opcode, ping = receive(stream)
                assert opcode == 3
                send(connection, 4, ping)
                opcode, _ = receive(stream)
                assert opcode == 3
                send(connection, 2, {})
            connection, _ = server.accept()
            with connection, connection.makefile("rb") as stream:
                connection.settimeout(5)
                ready(connection, stream)
                for publishing in (True, False):
                    opcode, command = receive(stream)
                    assert opcode == 1 and command["cmd"] == "SET_ACTIVITY"
                    activity = command["args"].get("activity")
                    if publishing:
                        assert activity["state"] == "⭐ 8.4"
                        assert activity["status_display_type"] == 2
                        assert activity["details"] == "Example (2025)"
                    else:
                        assert activity is None
                    send(connection, 1, {"cmd": command["cmd"], "nonce": command["nonce"]})
            assert client.wait(timeout=5) == 0
        finally:
            if client.poll() is None:
                client.kill()
