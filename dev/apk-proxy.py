#!/usr/bin/env python3
"""Lets the Nomad test system (no network of its own but USB) reach Alpine's package mirror through this PC.

    python3 dev/apk-proxy.py          # listens on 172.16.42.2:8080 until stopped
    tablet: https_proxy=http://172.16.42.2:8080 apk add ...

Forwards HTTPS (CONNECT) to the one allowed host and nothing else; apk checks the certificate and the package
signatures itself, so this sees ciphertext only.
"""
import select, socket, socketserver

ALLOWED = ("cdn.alpinelinux.org", 443)


class Tunnel(socketserver.BaseRequestHandler):
    def handle(self):
        request = self.request.recv(4096).split(b"\r\n")[0].split()
        if len(request) != 3 or request[0] != b"CONNECT" or request[1].decode() != "%s:%d" % ALLOWED:
            self.request.sendall(b"HTTP/1.1 403 Forbidden\r\n\r\n")
            return
        with socket.create_connection(ALLOWED, timeout=30) as upstream:
            self.request.sendall(b"HTTP/1.1 200 Connection established\r\n\r\n")
            pair = {self.request: upstream, upstream: self.request}
            while True:
                for ready in select.select(list(pair), [], [], 120)[0] or [None]:
                    data = ready.recv(65536) if ready else b""
                    if not data:
                        return
                    pair[ready].sendall(data)


if __name__ == "__main__":
    socketserver.ThreadingTCPServer.allow_reuse_address = True
    socketserver.ThreadingTCPServer.daemon_threads = True
    socketserver.ThreadingTCPServer(("172.16.42.2", 8080), Tunnel).serve_forever()
