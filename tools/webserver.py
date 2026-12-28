#!/usr/bin/env python3
"""Test web server for tools/check.sh.

Serves the files in a directory, answers every POST with the size and
CRC-32 of what it received, and sends /chunked in chunked encoding.
POST /v1/messages and /v1/chat/completions imitate the two common model
APIs: they check the key ("test-key") and echo the last message back.
With a certificate chain and key it speaks HTTPS (TLS 1.3 only).

  webserver.py DIRECTORY PORT [CHAIN.pem KEY.pem]
"""
import http.server
import json
import ssl
import sys
import zlib

directory, port = sys.argv[1], int(sys.argv[2])


class Handler(http.server.SimpleHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def __init__(self, *args, **kwargs):
        super().__init__(*args, directory=directory, **kwargs)

    def do_GET(self):
        if self.path != "/chunked":
            return super().do_GET()
        self.send_response(200)
        self.send_header("Transfer-Encoding", "chunked")
        self.end_headers()
        for i in range(200):
            piece = (f"line {i:03} of a chunked reply " + "." * (i % 50) + "\n").encode()
            self.wfile.write(f"{len(piece):x}\r\n".encode() + piece + b"\r\n")
        self.wfile.write(b"0\r\n\r\n")

    def model_api(self):
        request = json.loads(self.rfile.read(int(self.headers.get("Content-Length", "0"))))
        anthropic = self.path == "/v1/messages"
        key = self.headers.get("x-api-key") if anthropic else self.headers.get("Authorization", "")[7:]
        if key != "test-key":
            status, reply = 401, {"type": "error", "error": {"type": "authentication_error", "message": "invalid x-api-key"}}
        else:
            turns = [m for m in request["messages"] if m["role"] != "system"]
            # Leave a trace the test can fetch afterwards.
            with open(f"{directory}/last.txt", "w") as trace:
                trace.write(f"turns={len(turns)} last={turns[-1]['content']}\n")
            text = f"Echo {len(turns)} from {request['model']}: \"{turns[-1]['content']}\"\nZa\u017c\u00f3\u0142\u0107 g\u0119\u015bl\u0105 ja\u017a\u0144."
            if anthropic:
                reply = {"id": "msg_test", "type": "message", "role": "assistant", "model": request["model"],
                         "content": [{"type": "text", "text": text}], "stop_reason": "end_turn"}
            else:
                reply = {"choices": [{"index": 0, "message": {"role": "assistant", "content": text}}]}
            status = 200
        body = json.dumps(reply).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_POST(self):
        if self.path in ("/v1/messages", "/v1/chat/completions"):
            return self.model_api()
        left = int(self.headers.get("Content-Length", "0"))
        crc, size = 0, left
        while left:
            piece = self.rfile.read(min(left, 65536))
            if not piece:
                break
            crc = zlib.crc32(piece, crc)
            left -= len(piece)
        body = f"received {size - left} bytes, crc {crc:08x}\n".encode()
        self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):
        pass


server = http.server.ThreadingHTTPServer(("127.0.0.1", port), Handler)
if len(sys.argv) > 4:
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.minimum_version = ssl.TLSVersion.TLSv1_3
    context.load_cert_chain(sys.argv[3], sys.argv[4])
    server.socket = context.wrap_socket(server.socket, server_side=True)
server.serve_forever()
